//! A keygroup GainMatrix's cells and the macros that crossfade them.

use kontra_ir as ir;
use kontra_law::uvi::{KEY_SOURCE, LOWER_KEY_FOLLOW, UPPER_KEY_FOLLOW};
use roxmltree::Node;

use super::{flag, index_of, modulation, num, source_node};

const MIDI_KEY_MAX: u8 = 127;
const KEY_FOLLOW_CENTER: u8 = 60;
const KEY_FOLLOW_MAX: u8 = 120;

fn xfer(source: ir::Source, table: Vec<f32>, stepped: bool) -> ir::Transfer {
    ir::Transfer {
        source,
        table,
        stepped,
        ..Default::default()
    }
}

fn const_xfer(value: f32) -> ir::Transfer {
    xfer(ir::Source::Constant, vec![value], false)
}

fn is_plain_mod(c: Node) -> bool {
    !flag(c, "Inverted") && !flag(c, "ConnectionMode")
}

fn clamped_ratio(program: Node, c: Node) -> Option<f32> {
    Some(held_ratio(program, c)?.clamp(-1.0, 1.0))
}

fn is_leaf_macro(node: Node) -> bool {
    node.has_tag_name("ConstantModulation") && inputs(node).next().is_none()
}

fn dest_children<'a, 'input>(
    node: Node<'a, 'input>,
    dest: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    children(node).filter(move |c| c.attribute("Destination") == Some(dest))
}

/// The factor a cell's connection holds it at: a macro at its saved value,
/// or one with live inputs only when `saved`.
pub(super) fn held(program: Node, connection: Node, saved: bool) -> Option<f32> {
    if flag(connection, "Bypass") {
        return Some(1.0);
    }
    let source = source_node(program, connection)?;
    if !source.has_tag_name("ConstantModulation") || (!saved && inputs(source).next().is_some()) {
        return None;
    }
    let (r, table) = cell_law(connection)?;
    let x = num(source, "Value", 0.0).ok()? as f32;
    Some(scale(r, read(&table, x).unwrap_or(x)))
}

/// A cell's connection from a macro with live inputs, lowered onto `group`.
pub(super) fn live(program: Node, connection: Node, group: &mut ir::Group) -> Option<ir::Source> {
    let source = source_node(program, connection)?;
    if flag(connection, "Bypass") || !source.has_tag_name("ConstantModulation") {
        return None;
    }
    let (r, table) = cell_law(connection)?;
    let mut blend = ir::Blend {
        base: num(source, "Value", 0.0).ok()? as f32,
        terms: Vec::new(),
    };
    for input in inputs(source) {
        if num(input, "Ratio", 1.0).ok()? == 0.0 {
            continue;
        }
        blend
            .terms
            .push(term(program, input, Some(&mut group.lfos))?);
    }
    let blend = ir::Source::Blend(index_of(&mut group.blends, blend));
    let points = if table.is_empty() {
        vec![0.0, 1.0]
    } else {
        table
    };
    let table = points.iter().map(|&m| scale(r, m)).collect();
    Some(ir::Source::Shaped(index_of(
        &mut group.shapers,
        xfer(blend, table, false),
    )))
}

/// An additive connection as a blend's term (or centered macro delta when `ConnectionMode=1`).
pub(super) fn term(
    program: Node,
    input: Node,
    mut lfos: Option<&mut Vec<ir::Lfo>>,
) -> Option<ir::Term> {
    if flag(input, "ConnectionMode") {
        let m = source_node(program, input)?;
        let id = live_macro(program, m)?;
        let m0 = num(m, "Value", 0.0).ok()? as f32;
        let amount = num(input, "Ratio", 1.0).ok()? as f32;
        return Some(ir::Term {
            input: xfer(ir::Source::Macro(id), vec![-m0, 1.0 - m0], false),
            amount,
            factors: Vec::new(),
        });
    }
    let mut amount = num(input, "Ratio", 1.0).ok()? as f32;
    let mut factors = Vec::new();
    for f in dest_children(input, "Ratio") {
        let factor = factor(program, f, lfos.as_deref_mut())?;
        if factor.input.source == ir::Source::Constant {
            amount *= factor.at(factor.input.apply(1.0));
        } else {
            factors.push(factor);
        }
    }
    let input = read_through(program, input, lfos)?;
    (input.source != ir::Source::Constant).then_some(ir::Term {
        input,
        amount,
        factors,
    })
}

/// A connection on a multiplicative parameter as its scaling factor.
pub(super) fn factor(
    program: Node,
    connection: Node,
    lfos: Option<&mut Vec<ir::Lfo>>,
) -> Option<ir::Factor> {
    (!flag(connection, "ConnectionMode"))
        .then(|| {
            Some(ir::Factor {
                depth: clamped_ratio(program, connection)?,
                input: read_through(program, connection, lfos)?,
            })
        })
        .flatten()
}

/// A multiplicative connection onto a script knob as a table of `f − 1`.
pub(super) fn knob_scale(
    program: Node,
    connection: Node,
    lfos: Option<&mut Vec<ir::Lfo>>,
) -> Option<ir::Transfer> {
    let depth = clamped_ratio(program, connection)?;
    let input = read_through(program, connection, lfos)?;
    let factor = ir::Factor {
        input: input.clone(),
        depth,
    };
    let table = if input.table.is_empty() {
        vec![factor.at(0.0) - 1.0, factor.at(1.0) - 1.0]
    } else {
        input.table.iter().map(|&y| factor.at(y) - 1.0).collect()
    };
    Some(ir::Transfer { table, ..input })
}

/// `connection`'s [`transfer`], reversing its table when `Inverted`.
fn read_through(
    program: Node,
    connection: Node,
    lfos: Option<&mut Vec<ir::Lfo>>,
) -> Option<ir::Transfer> {
    let mut t = transfer(program, connection, lfos)?;
    if flag(connection, "Inverted") {
        let bipolar = source_node(program, connection).is_some_and(|n| flag(n, "Bipolar"));
        let swing = matches!(t.source, ir::Source::PitchBend | ir::Source::Lfo(_));
        let unipolar = !bipolar
            && matches!(
                t.source,
                ir::Source::Controller(_) | ir::Source::Script(_) | ir::Source::Macro(_)
            );
        if !unipolar && !(swing && !t.table.is_empty()) {
            return None;
        }
        if t.table.is_empty() {
            t.table = vec![0.0, 1.0];
        }
        t.table.reverse();
    }
    Some(t)
}

pub(super) fn held_ratio(program: Node, connection: Node) -> Option<f32> {
    ratio(program, connection, false, false)
}

pub(super) fn unkeyed_ratio(program: Node, connection: Node) -> Option<f32> {
    ratio(program, connection, true, true)
}

pub(super) fn unmacroed_ratio(program: Node, connection: Node) -> Option<f32> {
    ratio(program, connection, false, true)
}

fn ratio(program: Node, connection: Node, keys: bool, macros: bool) -> Option<f32> {
    let mut r = num(connection, "Ratio", 1.0).ok()? as f32;
    for f in dest_children(connection, "Ratio") {
        if (keys && key_factor(program, f).is_some())
            || (macros && macro_factor(program, f).is_some())
        {
            continue;
        }
        let input = match transfer(program, f, None)? {
            ir::Transfer {
                source: ir::Source::Macro(_),
                table,
                ..
            } => {
                let x = num(source_node(program, f)?, "Value", 0.0).ok()? as f32;
                const_xfer(read(&table, x).unwrap_or(x))
            }
            t => t,
        };
        if !is_plain_mod(f) || input.source != ir::Source::Constant {
            return None;
        }
        r *= scale(clamped_ratio(program, f)?, input.apply(1.0));
    }
    Some(r)
}

/// A connection from a key source on a ratio, tabulated across MIDI keys 0..=127.
pub(super) fn key_factor(program: Node, connection: Node) -> Option<ir::Factor> {
    if !is_plain_mod(connection) {
        return None;
    }
    let source = connection.attribute("Source")?;
    let key: fn(f32) -> f32 = match source {
        "@VoiceParam Key" => |x| KEY_SOURCE.eval(x / f32::from(MIDI_KEY_MAX)),
        "@VoiceParam KeyFollow" => |x| {
            let c = f32::from(KEY_FOLLOW_CENTER);
            let k = if x < c {
                LOWER_KEY_FOLLOW.eval(x / c)
            } else {
                UPPER_KEY_FOLLOW.eval((x.min(f32::from(KEY_FOLLOW_MAX)) - c) / c)
            };
            (k + 1.0) / 2.0
        },
        "@VoiceParam LinearKeyFollow" => |x| {
            let c = f32::from(KEY_FOLLOW_CENTER);
            (((x - c) / c).clamp(-1.0, 1.0) + 1.0) / 2.0
        },
        _ => return None,
    };
    let table = mapper(connection)?;
    let bipolar = source != "@VoiceParam Key";
    let points = (0..128u8)
        .map(|k| {
            let pos = key(f32::from(k));
            match read(&table, pos) {
                Some(y) if bipolar => (y + 1.0) / 2.0,
                Some(y) => y,
                None => pos,
            }
        })
        .collect();
    Some(ir::Factor {
        input: xfer(ir::Source::Key, points, false),
        depth: clamped_ratio(program, connection)?,
    })
}

/// A live macro on a ratio as a scaling factor.
pub(super) fn macro_factor(program: Node, connection: Node) -> Option<ir::Factor> {
    if !is_plain_mod(connection) {
        return None;
    }
    let input = transfer(program, connection, None)?;
    matches!(input.source, ir::Source::Macro(_)).then_some(())?;
    Some(ir::Factor {
        input,
        depth: clamped_ratio(program, connection)?,
    })
}

pub(super) fn macro_factors(program: Node, connection: Node) -> Vec<ir::Factor> {
    dest_children(connection, "Ratio")
        .filter_map(|f| macro_factor(program, f))
        .collect()
}

/// Whether a modulator is bipolar (an LFO is unless it says not).
pub(super) fn bipolar(node: Node) -> bool {
    num(node, "Bipolar", 1.0).is_ok_and(|b| b != 0.0)
}

fn scale(r: f32, m: f32) -> f32 {
    if r < 0.0 {
        1.0 + r * m
    } else {
        1.0 - r + r * m
    }
}

fn cell_law(connection: Node) -> Option<(f32, Vec<f32>)> {
    let result = (is_plain_mod(connection) && children(connection).next().is_none())
        .then(|| {
            let r = (num(connection, "Ratio", 1.0).ok()? as f32).clamp(-1.0, 1.0);
            Some((r, centred(connection, mapper(connection)?)))
        })
        .flatten();
    super::provenance::record("uvi.matrix_cell.v1", connection, &(), &result);
    result
}

fn read(table: &[f32], x: f32) -> Option<f32> {
    (!table.is_empty()).then(|| xfer(ir::Source::Constant, table.to_vec(), false).apply(x))
}

/// The connection's mapper scaled by `Max` (or `-Min` below zero); empty for none.
pub(super) fn mapper(connection: Node) -> Option<Vec<f32>> {
    if connection.attribute("Mapper").is_none_or(str::is_empty) {
        return Some(Vec::new());
    }
    let node = mapper_node(connection)?;
    if flag(node, "Integer") {
        return None;
    }
    let (max, min) = (
        num(node, "Max", 1.0).ok()? as f32,
        num(node, "Min", 0.0).ok()? as f32,
    );
    node.text()
        .unwrap_or_default()
        .split_whitespace()
        .map(|p| {
            let v: f32 = p.replace(',', ".").parse().ok()?;
            Some(if v >= 0.0 { v * max } else { -v * min })
        })
        .collect()
}

fn mapper_node<'a, 'i>(connection: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let name = connection.attribute("Mapper").filter(|m| !m.is_empty())?;
    connection
        .ancestors()
        .filter_map(|a| a.children().find(|n| n.has_tag_name("Mappers")))
        .flat_map(|m| m.children())
        .find(|n| n.attribute("Name") == Some(name))
}

/// Re-centres a bipolar mapper (`Min < 0`) to `(y + 1)/2` on multiplicative destinations.
pub(super) fn centred(connection: Node, mut table: Vec<f32>) -> Vec<f32> {
    if centres(connection) {
        table.iter_mut().for_each(|v| *v = (*v + 1.0) / 2.0);
    }
    table
}

pub(super) fn centres(connection: Node) -> bool {
    mapper_node(connection).is_some_and(|m| num(m, "Min", 0.0).is_ok_and(|v| v < 0.0))
}

/// A connection's source through its mapper.
pub(super) fn transfer(
    program: Node,
    connection: Node,
    mut lfos: Option<&mut Vec<ir::Lfo>>,
) -> Option<ir::Transfer> {
    let mut table = mapper(connection)?;
    let stepped = discrete(connection);
    let name = connection.attribute("Source")?;
    let source = if let Some(cc) = name.strip_prefix("@MIDI CC ") {
        ir::Source::Controller(cc.trim().parse().ok()?)
    } else if name == "@PitchBend" {
        ir::Source::PitchBend
    } else {
        let node = source_node(program, connection)?;
        if node.has_tag_name("ScriptEventModulation") {
            let source = ir::Source::Script(node.attribute("EventId")?.parse().ok()?);
            if flag(node, "Bipolar") && table.len() >= 2 {
                let last = (table.len() - 1) as f32;
                table = (0..table.len())
                    .map(|k| read(&table, 0.5 + 0.5 * k as f32 / last))
                    .collect::<Option<_>>()?;
            }
            return Some(xfer(source, table, stepped));
        } else if let Some(id) = live_macro(program, node) {
            ir::Source::Macro(id)
        } else if is_leaf_macro(node) {
            let x = num(node, "Value", 0.0).ok()? as f32;
            let value = if table.is_empty() {
                x
            } else {
                xfer(ir::Source::Constant, table, stepped).apply(x)
            };
            return Some(const_xfer(value));
        } else if let (Some((lfo, d)), Some(lfos)) = (modulation::lfo(node), lfos.as_deref_mut())
            && (d == 1.0 || table.is_empty())
        {
            if d != 1.0 {
                table = vec![(1.0 - d) / 2.0, (1.0 + d) / 2.0];
            }
            ir::Source::Lfo(index_of(lfos, lfo))
        } else if node.has_tag_name("StepEnvelope")
            && table.is_empty()
            && let (Some((lfo, steps, smooth_s)), Some(lfos)) = (modulation::steps(node), lfos)
        {
            return Some(ir::Transfer {
                source: ir::Source::Lfo(index_of(lfos, lfo)),
                table: steps,
                smooth_s,
                stepped: false,
            });
        } else if node.has_tag_name("LFO") || node.has_tag_name("MultiLFO") {
            return Some(const_xfer(read(&table, 0.5).unwrap_or(0.0)));
        } else {
            return None;
        }
    };
    Some(xfer(source, table, stepped))
}

pub(super) fn discrete(connection: Node) -> bool {
    mapper_node(connection).is_some_and(|m| flag(m, "Discrete"))
}

/// The [`ir::Source::Macro`] id for a script-controlled or public leaf macro (`128·owner + n`).
pub(crate) fn live_macro(program: Node, node: Node) -> Option<u16> {
    if !is_leaf_macro(node) {
        return None;
    }
    let scripted = |owner: Node| {
        owner
            .children()
            .filter(|c| c.has_tag_name("EventProcessors") || c.has_tag_name("Scripts"))
            .flat_map(|c| c.children())
            .any(|p| p.has_tag_name("ScriptProcessor") && !flag(p, "Bypass"))
    };
    let layers = || {
        program
            .children()
            .filter(|c| c.has_tag_name("Layers"))
            .flat_map(|c| c.children())
            .filter(Node::is_element)
    };
    let owner = node.parent()?.parent()?;
    let owner_idx = if owner == program {
        0
    } else {
        1 + layers().position(|l| l == owner)?
    };
    let exposed_macro = flag(node, "Public");
    (scripted(program) || layers().any(scripted) || exposed_macro).then_some(())?;
    let n = owner
        .children()
        .filter(|c| c.has_tag_name("ControlSignalSources") || c.has_tag_name("Modulators"))
        .flat_map(|c| c.children())
        .filter(Node::is_element)
        .take_while(|&sib| sib != node)
        .count();
    (n < 128 && owner_idx < 256).then(|| 128 * owner_idx as u16 + n as u16)
}

fn inputs<'a, 'input>(source: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    dest_children(source, "Value")
}

/// A node's active connections.
pub(super) fn children<'a, 'input>(
    node: Node<'a, 'input>,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(|c| c.has_tag_name("Connections"))
        .flat_map(|c| c.children())
        .filter(|c| c.has_tag_name("SignalConnection") && !flag(*c, "Bypass"))
}

#[cfg(test)]
mod tests {
    use super::{
        KEY_FOLLOW_CENTER, KEY_FOLLOW_MAX, KEY_SOURCE, LOWER_KEY_FOLLOW, MIDI_KEY_MAX,
        UPPER_KEY_FOLLOW,
    };

    #[test]
    fn key_source_preserves_all_midi_values() {
        for key in 0..=MIDI_KEY_MAX {
            let x = key as f32;
            assert_eq!(
                KEY_SOURCE.eval(x / f32::from(MIDI_KEY_MAX)),
                x / f32::from(MIDI_KEY_MAX),
                "key {key}"
            );
        }
    }

    #[test]
    fn lower_key_follow_preserves_all_midi_values() {
        for key in 0..KEY_FOLLOW_CENTER {
            let x = key as f32;
            let center = f32::from(KEY_FOLLOW_CENTER);
            assert_eq!(
                LOWER_KEY_FOLLOW.eval(x / center),
                (x / center).powi(2) - 1.0,
                "key {key}"
            );
        }
    }

    #[test]
    fn upper_key_follow_preserves_all_midi_values() {
        for key in KEY_FOLLOW_CENTER..=MIDI_KEY_MAX {
            let x = key as f32;
            let center = f32::from(KEY_FOLLOW_CENTER);
            let limit = f32::from(KEY_FOLLOW_MAX);
            assert_eq!(
                UPPER_KEY_FOLLOW.eval((x.min(limit) - center) / center),
                ((x.min(limit) - center) / center).sqrt(),
                "key {key}"
            );
        }
    }
}
