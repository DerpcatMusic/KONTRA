use flate2::bufread::{DeflateDecoder, ZlibDecoder};
use std::fmt::Display;
use std::io::Read;

use crate::nks::error::NKSError;

/// Raw XML document stored inside Kontakt 1–4.1 NKS presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XMLDocument(String);

/// Root document kind of a Kontakt 1–4.1 XML preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlPresetKind {
    Program,
    Bank,
    Multi,
}

/// Structured representation of a Kontakt 1–4.1 XML preset (`<K2_Program>`,
/// `<K2_Bank>`, `<K2_Multi>`, or Kontakt 1 `<Program>`).
#[derive(Debug, Clone, PartialEq)]
pub struct XmlPreset {
    pub kind: XmlPresetKind,
    pub name: String,
    pub programs: Vec<XmlProgram>,
}

/// One instrument program decoded from a Kontakt 1–4.1 XML preset.
#[derive(Debug, Clone, PartialEq)]
pub struct XmlProgram {
    pub name: String,
    pub groups: Vec<XmlGroup>,
    pub zones: Vec<XmlZone>,
}

/// One group inside a Kontakt 1–4.1 XML program.
#[derive(Debug, Clone, PartialEq)]
pub struct XmlGroup {
    pub name: String,
    pub volume: Option<f32>,
    pub pan: Option<f32>,
    pub tune: Option<f32>,
}

/// One sample zone inside a Kontakt 1–4.1 XML program.
#[derive(Debug, Clone, PartialEq)]
pub struct XmlZone {
    pub group_index: Option<usize>,
    pub sample_file: String,
    pub root_key: Option<u8>,
    pub low_key: Option<u8>,
    pub high_key: Option<u8>,
    pub low_vel: Option<u8>,
    pub high_vel: Option<u8>,
    pub volume: Option<f32>,
    pub pan: Option<f32>,
    pub tune: Option<f32>,
}

impl XMLDocument {
    pub fn from_utf8(data: &[u8]) -> Result<Self, std::string::FromUtf8Error> {
        Ok(Self(String::from_utf8(data.to_vec())?))
    }

    /// Decode Kontakt 1–4.1 XML bytes, accepting UTF-8 first and falling back to
    /// Windows-1252 for Latin-1 XML documents containing markup.
    pub fn from_bytes(data: &[u8]) -> Self {
        match std::str::from_utf8(data) {
            Ok(text) => Self(text.to_owned()),
            Err(_) => Self(encoding_rs::WINDOWS_1252.decode(data).0.into_owned()),
        }
    }

    /// Strict Kontakt 1–4.1 XML decode: accepts valid UTF-8, or Windows-1252 when the
    /// payload actually looks like XML markup (`<...>`), rejecting arbitrary binary garbage.
    pub fn from_xml_bytes(data: &[u8]) -> Result<Self, crate::Error> {
        if let Ok(text) = std::str::from_utf8(data) {
            return Ok(Self(text.to_owned()));
        }
        let trimmed = data
            .iter()
            .copied()
            .skip_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            .next();
        if trimmed == Some(b'<') && !data.contains(&0) {
            return Ok(Self(encoding_rs::WINDOWS_1252.decode(data).0.into_owned()));
        }
        Err(crate::Error::Static("Invalid Kontakt XML UTF-8"))
    }

    /// Borrow the raw XML text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_compressed_data(data: &[u8]) -> Result<Self, NKSError> {
        let mut decompressed = Vec::new();
        let mut zlib = ZlibDecoder::new(data).take((128 << 20) + 1);
        if zlib.read_to_end(&mut decompressed).is_err() || decompressed.is_empty() {
            decompressed.clear();
            let mut raw = DeflateDecoder::new(data).take((128 << 20) + 1);
            raw.read_to_end(&mut decompressed)?;
        }
        if decompressed.len() > 128 << 20 {
            return Err(NKSError::Decompression(
                "Expanded Kontakt XML exceeds decode limit".into(),
            ));
        }
        Self::from_xml_bytes(&decompressed)
            .map_err(|_| NKSError::Decompression("Invalid Kontakt XML UTF-8".into()))
    }

    /// Parse Kontakt 1–4.1 `<K2_Program>`, `<Program>`, `<K2_Bank>`, or `<K2_Multi>` XML
    /// into a structured [`XmlPreset`].
    pub fn parse_preset(&self) -> Option<XmlPreset> {
        let text = self.0.as_str();
        let (kind, root_tag) = if find_element(text, "K2_Multi").is_some() {
            (XmlPresetKind::Multi, "K2_Multi")
        } else if find_element(text, "K2_Bank").is_some() {
            (XmlPresetKind::Bank, "K2_Bank")
        } else if find_element(text, "K2_Program").is_some() {
            (XmlPresetKind::Program, "K2_Program")
        } else if find_element(text, "Program").is_some() {
            (XmlPresetKind::Program, "Program")
        } else {
            return None;
        };

        let (root_attrs, root_body) = find_element(text, root_tag)?;
        let root_name = attr(root_attrs, "name").unwrap_or_default();

        let programs = match kind {
            XmlPresetKind::Program => vec![parse_xml_program(root_attrs, root_body)],
            XmlPresetKind::Bank | XmlPresetKind::Multi => {
                let mut progs = Vec::new();
                for (a, b) in find_all_elements(root_body, "K2_Program") {
                    progs.push(parse_xml_program(a, b));
                }
                if progs.is_empty() {
                    for (a, b) in find_all_elements(root_body, "Program") {
                        progs.push(parse_xml_program(a, b));
                    }
                }
                progs
            }
        };

        Some(XmlPreset {
            kind,
            name: root_name,
            programs,
        })
    }
}

impl Display for XMLDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_fmt(format_args!("{}", self.0))
    }
}

fn parse_xml_program(attrs: &str, body: &str) -> XmlProgram {
    let name = attr(attrs, "name").unwrap_or_default();
    let mut groups = Vec::new();
    for (g_attrs, g_body) in find_all_elements(body, "Group") {
        let g_name = attr(g_attrs, "name").unwrap_or_default();
        groups.push(XmlGroup {
            name: g_name,
            volume: param_f32(g_body, "volume"),
            pan: param_f32(g_body, "pan"),
            tune: param_f32(g_body, "tune"),
        });
    }

    let mut zones = Vec::new();
    for (z_attrs, z_body) in find_all_elements(body, "Zone") {
        let group_index = attr(z_attrs, "groupIdx")
            .or_else(|| attr(z_attrs, "groupIndex"))
            .and_then(|s| s.parse::<usize>().ok());
        let sample_file = find_element(z_body, "Sample")
            .and_then(|(s_attrs, s_body)| {
                attr(s_attrs, "file")
                    .or_else(|| attr(s_attrs, "fileEx"))
                    .or_else(|| param_str(s_body, "file"))
                    .or_else(|| param_str(s_body, "fileEx"))
            })
            .or_else(|| attr(z_attrs, "file"))
            .or_else(|| param_str(z_body, "file"))
            .unwrap_or_default();
        zones.push(XmlZone {
            group_index,
            sample_file,
            root_key: param_u8(z_body, "rootKey"),
            low_key: param_u8(z_body, "lowKey"),
            high_key: param_u8(z_body, "highKey"),
            low_vel: param_u8(z_body, "lowVelocity").or_else(|| param_u8(z_body, "lowVel")),
            high_vel: param_u8(z_body, "highVelocity").or_else(|| param_u8(z_body, "highVel")),
            volume: param_f32(z_body, "volume"),
            pan: param_f32(z_body, "pan"),
            tune: param_f32(z_body, "tune"),
        });
    }

    XmlProgram {
        name,
        groups,
        zones,
    }
}

fn find_element<'a>(text: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    find_all_elements(text, tag).into_iter().next()
}

fn find_all_elements<'a>(text: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut offset = 0usize;
    while let Some(rel) = text[offset..].find(&open) {
        let start = offset + rel;
        let after_name = start + open.len();
        let Some(&next) = text.as_bytes().get(after_name) else {
            break;
        };
        if !matches!(next, b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
            offset = after_name;
            continue;
        }
        let Some(gt_rel) = text[after_name..].find('>') else {
            break;
        };
        let gt = after_name + gt_rel;
        let attrs = &text[after_name..gt];
        if attrs.trim_end().ends_with('/') {
            let trimmed = attrs.trim_end().trim_end_matches('/');
            out.push((trimmed, ""));
            offset = gt + 1;
            continue;
        }
        let body_start = gt + 1;
        let Some(end_rel) = text[body_start..].find(&close) else {
            break;
        };
        let body_end = body_start + end_rel;
        out.push((attrs, &text[body_start..body_end]));
        offset = body_end + close.len();
    }
    out
}

fn attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let mut offset = 0usize;
    while let Some(rel) = attrs[offset..].find(&needle) {
        let pos = offset + rel;
        let boundary = pos == 0 || attrs.as_bytes()[pos - 1].is_ascii_whitespace();
        if boundary {
            let val_start = pos + needle.len();
            let val_end = attrs[val_start..].find('"')? + val_start;
            return Some(unescape_basic_xml(&attrs[val_start..val_end]));
        }
        offset = pos + needle.len();
    }
    None
}

fn param_str(body: &str, name: &str) -> Option<String> {
    for (p_attrs, _) in find_all_elements(body, "Value") {
        if attr(p_attrs, "name").as_deref() == Some(name) {
            if let Some(val) = attr(p_attrs, "value") {
                return Some(val);
            }
        }
    }
    for (p_attrs, _) in find_all_elements(body, "Parameter") {
        if attr(p_attrs, "name").as_deref() == Some(name) {
            if let Some(val) = attr(p_attrs, "value") {
                return Some(val);
            }
        }
    }
    None
}

fn param_f32(body: &str, name: &str) -> Option<f32> {
    param_str(body, name)?.parse::<f32>().ok()
}

fn param_u8(body: &str, name: &str) -> Option<u8> {
    param_str(body, name)?.parse::<u8>().ok()
}

fn unescape_basic_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_k2_program_bank_and_multi_xml_presets() {
        let xml = XMLDocument::from_bytes(
            br#"<?xml version="1.0" encoding="ISO-8859-1"?>
<K2_Program name="Warm Pad &amp; Brass">
  <Groups>
    <Group name="Main">
      <Value name="volume" value="0.75"/>
      <Value name="pan" value="-0.25"/>
      <Value name="tune" value="0.0"/>
    </Group>
  </Groups>
  <Zones>
    <Zone groupIdx="0">
      <Sample file="Samples/Pad_C3.wav"/>
      <Value name="rootKey" value="60"/>
      <Value name="lowKey" value="48"/>
      <Value name="highKey" value="72"/>
      <Value name="lowVelocity" value="1"/>
      <Value name="highVelocity" value="127"/>
    </Zone>
  </Zones>
</K2_Program>"#,
        );
        let parsed = xml.parse_preset().expect("K2_Program should parse");
        assert_eq!(parsed.kind, XmlPresetKind::Program);
        assert_eq!(parsed.name, "Warm Pad & Brass");
        assert_eq!(parsed.programs.len(), 1);
        let prog = &parsed.programs[0];
        assert_eq!(prog.groups.len(), 1);
        assert_eq!(prog.groups[0].name, "Main");
        assert_eq!(prog.groups[0].volume, Some(0.75));
        assert_eq!(prog.zones.len(), 1);
        assert_eq!(prog.zones[0].sample_file, "Samples/Pad_C3.wav");
        assert_eq!(prog.zones[0].root_key, Some(60));
        assert_eq!(prog.zones[0].low_key, Some(48));
        assert_eq!(prog.zones[0].high_key, Some(72));

        // Multi with two programs + Latin-1 character in name.
        let mut multi_bytes = b"<K2_Multi name=\"Orchester\">".to_vec();
        multi_bytes.extend_from_slice(b"<K2_Program name=\"Fl\xf6te\"></K2_Program>");
        multi_bytes.extend_from_slice(b"<K2_Program name=\"Oboe\"></K2_Program></K2_Multi>");
        let multi = XMLDocument::from_bytes(&multi_bytes)
            .parse_preset()
            .expect("K2_Multi should parse");
        assert_eq!(multi.kind, XmlPresetKind::Multi);
        assert_eq!(multi.programs.len(), 2);
        assert_eq!(multi.programs[0].name, "Flöte");
        assert_eq!(multi.programs[1].name, "Oboe");
    }
}
