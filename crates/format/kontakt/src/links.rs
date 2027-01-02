//! MIDI automation: the controllers an instrument ties to its script
//! controls (Kontakt's Automation tab, "Learn MIDI CC# Automation").
//!
//! Each assignment is a BAutomationObject in the program's private data.
//! Its reader (Kontakt 8.13 [ref]) takes, after the object's
//! structured flag and version: the source kind ([ref], 0..=2), a
//! byte, (0x70 only: a byte), the controller (u16), the slot (i32),
//! (0x71 only: an i32), the range's from and to (f32), and the parameter's
//! name, which for a script control is
//! `pts_script_<knob|slider|switch|xy>_<slot>_<n>`: the slot's `n`th
//! declared control of that kind. Dolce's Legato ties CC 1 to
//! `pts_script_slider_2_40` (its Dynamics, slot 2's 41st slider) and
//! CC 11 to `_2_42` (Expression); in Kontakt CC 1 at 0 turns that knob to 0
//! and the sound drops 18.9 dB.

use kontra_ir as ir;

/// Source kind 1: a MIDI controller (every assignment in the corpus).
const MIDI: i32 = 1;

/// Non-script MIDI automation target parsed from `BAutomationObject`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HostLink {
    pub cc: u8,
    pub from: f32,
    pub to: f32,
    pub name: String,
    /// The modulator or effect slot the parameter is on.
    pub slot: i32,
}

/// The MIDI assignments in a program's private data: those on script
/// controls, each with its script slot, and the host-parameter links of the rest.
// ponytail: finds the objects by their own framing instead of decoding
// the program's private fields before them; decode those when another
// field there is needed.
pub(crate) fn links(private: &[u8]) -> (Vec<(u8, ir::CcLink)>, Vec<HostLink>) {
    let (mut links, mut others) = (Vec::new(), Vec::new());
    let mut at = 0;
    while at < private.len() {
        match record(private.get(at..).unwrap_or_default()) {
            Some((len, found)) => {
                match found {
                    Some(Ok(link)) => links.push(link),
                    Some(Err(host)) => others.push(host),
                    None => {}
                }
                at += len;
            }
            None => at += 1,
        }
    }
    (links, others)
}

/// The knobs the MIDI assignments in a group's own private data move, and
/// the names of those on a parameter KONTRA has no such knob for.
pub(crate) fn group_links(private: &[u8]) -> (Vec<ir::KnobLink>, Vec<String>) {
    use ir::GroupKnob as K;
    let (mut knobs, mut others) = (Vec::new(), Vec::new());
    for link in links(private).1 {
        let knob = match link.name.as_str() {
            "attack" => K::Attack,
            "hold" => K::Hold,
            "decay" => K::Decay,
            "sustain" => K::Sustain,
            "release" => K::Release,
            "insert_effect_output_gain" => K::InsertOutput,
            _ => {
                others.push(link.name);
                continue;
            }
        };
        match u8::try_from(link.slot) {
            Ok(slot) => knobs.push(ir::KnobLink {
                cc: link.cc,
                knob,
                slot,
                from: link.from,
                to: link.to,
            }),
            Err(_) => others.push(link.name),
        }
    }
    (knobs, others)
}

/// A MIDI assignment: on a script control (its slot and link), or a
/// host/program parameter it moves.
type Found = Result<(u8, ir::CcLink), HostLink>;

/// One BAutomationObject at the start of `b`: its length and, when it is
/// a MIDI controller, the link on a script control or else the host link.
fn record(b: &[u8]) -> Option<(usize, Option<Found>)> {
    let mut r = Reader(b, 0);
    let version = match (r.u8()?, r.u16()?) {
        (0, v @ (0x70 | 0x71)) => v,
        _ => return None,
    };
    let kind = r.i32()?;
    if !(0..=2).contains(&kind) {
        return None;
    }
    r.u8()?;
    if version == 0x70 {
        r.u8()?;
    }
    let cc = r.u16()?;
    // Where the parameter is, as a script addresses it: its slot, then (0x71
    // on) its generic index.
    let slot = r.i32()?;
    if version == 0x71 {
        r.i32()?;
    }
    let (from, to) = (r.f32()?, r.f32()?);
    let len = usize::try_from(r.u32()?).ok().filter(|&n| n <= 256)?;
    let name = std::str::from_utf8(r.bytes(len)?).ok()?;
    if !name.bytes().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    let cc_u8 = u8::try_from(cc).ok().filter(|&c| c < 128);
    let link = |(slot, control)| {
        Some((
            slot,
            ir::CcLink {
                cc: cc_u8?,
                control,
                from,
                to,
            },
        ))
    };
    let found = if kind == MIDI {
        if let Some(script_link) = script_control(name).and_then(link) {
            Some(Ok(script_link))
        } else {
            cc_u8.map(|cc| {
                Err(HostLink {
                    cc,
                    from,
                    to,
                    name: name.to_owned(),
                    slot,
                })
            })
        }
    } else {
        None
    };
    Some((r.1, found))
}

/// `pts_script_slider_2_40` → slot 2, the 41st slider.
fn script_control(name: &str) -> Option<(u8, ir::Linked)> {
    let rest = name.strip_prefix("pts_script_")?;
    let (kind, rest) = rest.split_once('_')?;
    let (slot, n) = rest.split_once('_')?;
    let n = n.parse().ok()?;
    let control = match kind {
        "knob" => ir::Linked::Knob(n),
        "slider" => ir::Linked::Slider(n),
        "switch" => ir::Linked::Switch(n),
        // ponytail: an XY pad's two axes; none in the corpus.
        _ => return None,
    };
    Some((slot.parse().ok()?, control))
}

struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let b = self.0.get(self.1..self.1.checked_add(n)?)?;
        self.1 += n;
        Some(b)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.array()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.array()?))
    }
}

#[cfg(test)]
mod tests {
    /// Dolce Legato's first two assignments, as stored, after unrelated bytes.
    #[test]
    fn dolces_wheel_and_expression_move_its_dynamics_and_expression_sliders() {
        let mut b = vec![0x05, 0, 0, 0, 0x05, 0, 0, 0];
        for (cc, n) in [(1u8, "40"), (11, "42")] {
            b.extend([0, 0x71, 0, 1, 0, 0, 0, 0, cc, 0, 2, 0, 0, 0]);
            b.extend([0xff; 4]);
            b.extend(0f32.to_le_bytes());
            b.extend(1f32.to_le_bytes());
            let name = format!("pts_script_slider_2_{n}");
            b.extend(u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
            b.extend(name.bytes());
        }
        let (links, others) = super::links(&b);
        assert!(others.is_empty());
        let got: Vec<_> = links
            .iter()
            .map(|(s, l)| (*s, l.cc, l.control, l.from, l.to))
            .collect();
        use kontra_ir::Linked::Slider;
        assert_eq!(
            got,
            [(2, 1, Slider(40), 0.0, 1.0), (2, 11, Slider(42), 0.0, 1.0)]
        );
    }

    #[test]
    fn non_script_host_automation_extracts_cc_range_and_name() {
        let mut b = vec![0, 0x71, 0, 1, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0];
        b.extend(0xffu32.to_le_bytes());
        b.extend(0.0f32.to_le_bytes());
        b.extend(0.793_7f32.to_le_bytes());
        let name = "volume";
        b.extend(u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
        b.extend(name.bytes());
        let (links, host) = super::links(&b);
        assert!(links.is_empty());
        assert_eq!(
            host,
            [super::HostLink {
                cc: 7,
                from: 0.0,
                to: 0.793_7,
                name: "volume".into(),
                slot: 0,
            }]
        );
    }

    /// The records on a group of a choir library's Marcato, whose dials only
    /// send the controllers: 82 on the attack knob, 83 on the output of the
    /// effect in slot 5. A parameter with no such knob is named.
    #[test]
    fn a_groups_learnt_controllers_move_its_own_knobs() {
        let mut b = vec![0x05, 0, 0, 0];
        for (cc, slot, generic, from, name) in [
            (82u8, 0i32, -1i32, 0.15f32, "attack"),
            (83, 5, 1, 0.0, "insert_effect_output_gain"),
            (1, 3, 1, 0.0, "tape_gain"),
        ] {
            b.extend([0, 0x71, 0, 1, 0, 0, 0, 0, cc, 0]);
            b.extend(slot.to_le_bytes());
            b.extend(generic.to_le_bytes());
            b.extend(from.to_le_bytes());
            b.extend(1f32.to_le_bytes());
            b.extend(u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
            b.extend(name.bytes());
        }
        let link = |cc, knob, slot, from| kontra_ir::KnobLink {
            cc,
            knob,
            slot,
            from,
            to: 1.0,
        };
        use kontra_ir::GroupKnob::{Attack, InsertOutput};
        let (knobs, others) = super::group_links(&b);
        assert_eq!(
            knobs,
            [link(82, Attack, 0, 0.15), link(83, InsertOutput, 5, 0.0)]
        );
        assert_eq!(others, ["tape_gain"]);
        assert!((knobs[0].place(127) - 1.0).abs() < 1e-6);
        assert!((knobs[0].place(0) - 0.15).abs() < 1e-6);

        // An older record has one byte more and no generic index.
        let mut b = vec![0, 0x70, 0, 1, 0, 0, 0, 0, 0, 83, 0];
        b.extend(5i32.to_le_bytes());
        b.extend(0f32.to_le_bytes());
        b.extend(1f32.to_le_bytes());
        b.extend(25u32.to_le_bytes());
        b.extend(b"insert_effect_output_gain");
        let (knobs, _) = super::group_links(&b);
        assert_eq!(knobs, [link(83, InsertOutput, 5, 0.0)]);
    }
}
