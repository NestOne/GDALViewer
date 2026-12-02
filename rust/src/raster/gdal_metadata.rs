use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use terrio::Gcp;
use tiff::decoder::Decoder;
use tiff::tags::Tag;

use super::{MetadataSection, add_text, section};

pub(super) type Items = Vec<(String, String)>;

#[derive(Default)]
pub(super) struct Supplemental {
    pub(super) pam_path: Option<PathBuf>,
    pub(super) srs: Option<String>,
    pub(super) transform: Option<[f64; 6]>,
    pub(super) gcps: Vec<Gcp>,
    pub(super) gcp_srs: Option<String>,
    pub(super) bands: BTreeMap<usize, PamBand>,
    pub(super) tiff_nodata: Option<String>,
    domains: Vec<Domain>,
    notes: Items,
}

#[derive(Default)]
pub(super) struct PamBand {
    pub(super) description: Option<String>,
    pub(super) color: Option<String>,
    pub(super) scale: Option<f64>,
    pub(super) offset: Option<f64>,
    pub(super) nodata: Option<f64>,
    pub(super) nodata_text: Option<String>,
    pub(super) unit: Option<String>,
}

struct Domain {
    band: Option<usize>,
    name: String,
    items: Items,
}

impl Supplemental {
    pub(super) fn load(path: &Path, tiff: bool) -> Self {
        let mut extra = Self::default();
        if tiff {
            let (xml, nodata) = tiff_metadata(path);
            extra.tiff_nodata = nodata;
            if let Some(xml) = xml {
                match parse_xml(&xml) {
                    Ok(root) => extra.extend_tiff(&root),
                    Err(error) => extra
                        .notes
                        .push(("TIFF GDAL_METADATA".into(), error.to_string())),
                }
            }
        }
        let pam = super::terrio_reader::appended(path, ".aux.xml");
        if pam.is_file() {
            match read_pam(&pam) {
                Ok(root) if root.name == "PAMDataset" => {
                    extra.extend_pam(&root);
                    extra.pam_path = Some(pam);
                }
                Ok(_) => (),
                Err(error) => extra.notes.push((".aux.xml".into(), error.to_string())),
            }
        }
        extra
    }

    pub(super) fn band_items(&self, index: usize) -> &[(String, String)] {
        self.domains
            .iter()
            .find(|domain| domain.band == Some(index) && domain.name.is_empty())
            .map_or(&[], |domain| &domain.items)
    }

    pub(super) fn band_alias(&self, index: usize) -> Option<&str> {
        band_alias(
            self.domains
                .iter()
                .filter(|domain| domain.band == Some(index))
                .flat_map(|domain| &domain.items),
        )
    }

    pub(super) fn append_sections(&self, sections: &mut Vec<MetadataSection>, band_count: usize) {
        for domain in &self.domains {
            let label = match (domain.band, domain.name.as_str()) {
                (Some(index), _) if index >= band_count => continue,
                (Some(index), "") => format!("波段 {}", index + 1),
                (Some(index), domain) => format!("波段 {} · {domain}", index + 1),
                (None, "") => "元数据".into(),
                (None, domain) => domain.into(),
            };
            if let Some(section) = sections
                .iter_mut()
                .find(|existing| existing.name.eq_ignore_ascii_case(&label))
            {
                for (name, value) in &domain.items {
                    set_item(&mut section.items, name, value);
                }
            } else {
                section(sections, label, domain.items.clone());
            }
        }
        section(sections, "元数据读取状态", self.notes.clone());
    }

    fn put(&mut self, band: Option<usize>, domain: &str, name: &str, value: &str) {
        if let Some(group) = self
            .domains
            .iter_mut()
            .find(|group| group.band == band && group.name.eq_ignore_ascii_case(domain))
        {
            set_item(&mut group.items, name, value);
        } else {
            self.domains.push(Domain {
                band,
                name: domain.into(),
                items: vec![(name.into(), value.into())],
            });
        }
    }

    fn extend_tiff(&mut self, root: &XmlNode) {
        if root.name != "GDALMetadata" {
            return;
        }
        for item in root.children.iter().filter(|node| node.name == "Item") {
            let Some(name) = item.attr("name") else {
                continue;
            };
            let domain = item.attr("domain").unwrap_or_default();
            let band = item
                .attr("sample")
                .and_then(|band| band.parse::<usize>().ok());
            // The TIFF reader already supplies the other items from the default domain.
            if domain.is_empty() && !(band.is_some() && band_alias_priority(name).is_some()) {
                continue;
            }
            self.put(band, domain, name, item.text.trim());
        }
    }

    fn extend_pam(&mut self, root: &XmlNode) {
        self.srs = root.value("SRS").map(str::to_owned);
        self.transform = root.value("GeoTransform").and_then(|text| {
            let values = text
                .split(',')
                .map(|text| text.trim().parse::<f64>())
                .collect::<std::result::Result<Vec<_>, _>>()
                .ok()?;
            let values: [f64; 6] = values.try_into().ok()?;
            values
                .iter()
                .all(|value| value.is_finite())
                .then_some(values)
        });
        if let Some(gcps) = root.child("GCPList") {
            self.gcp_srs = gcps.attr("Projection").map(str::to_owned);
            self.gcps = gcps
                .children
                .iter()
                .filter(|node| node.name == "GCP")
                .filter_map(|node| {
                    let value = |name| node.attr(name)?.parse::<f64>().ok();
                    Some(Gcp {
                        id: node.attr("Id").unwrap_or_default().into(),
                        info: node.attr("Info").unwrap_or_default().into(),
                        pixel: value("Pixel")?,
                        line: value("Line")?,
                        x: value("X")?,
                        y: value("Y")?,
                        z: value("Z").unwrap_or(0.0),
                    })
                })
                .collect();
        }
        self.extend_pam_domains(root, None);
        for band in root
            .children
            .iter()
            .filter(|node| node.name == "PAMRasterBand")
        {
            let Some(index) = band
                .attr("band")
                .and_then(|value| value.parse::<usize>().ok())
                .and_then(|value| value.checked_sub(1))
            else {
                continue;
            };
            let field = |name| band.value(name).map(str::to_owned);
            let num = |name| band.value(name).and_then(|value| value.parse::<f64>().ok());
            self.bands.insert(
                index,
                PamBand {
                    description: field("Description"),
                    color: field("ColorInterp"),
                    scale: num("Scale"),
                    offset: num("Offset"),
                    nodata: num("NoDataValue"),
                    nodata_text: field("NoDataValue"),
                    unit: field("UnitType"),
                },
            );
            self.extend_pam_domains(band, Some(index));
        }
    }

    fn extend_pam_domains(&mut self, node: &XmlNode, band: Option<usize>) {
        for metadata in node
            .children
            .iter()
            .filter(|child| child.name == "Metadata")
        {
            let domain = metadata.attr("domain").unwrap_or_default();
            for item in metadata.children.iter().filter(|child| child.name == "MDI") {
                if let Some(name) = item.attr("key") {
                    self.put(band, domain, name, item.text.trim());
                }
            }
        }
    }
}

pub(super) fn band_alias<'a>(
    items: impl IntoIterator<Item = &'a (String, String)>,
) -> Option<&'a str> {
    items
        .into_iter()
        .filter_map(|(key, value)| {
            let value = value.trim();
            if value.is_empty() {
                return None;
            }
            Some((band_alias_priority(key)?, value))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, value)| value)
}

fn band_alias_priority(key: &str) -> Option<u8> {
    let matches = |names: &[&str]| {
        names
            .iter()
            .any(|name| key.trim().eq_ignore_ascii_case(name))
    };
    if matches(&["BAND_ALIAS", "BAND ALIAS", "BANDALIAS", "ALIAS", "波段别名"]) {
        Some(0)
    } else if matches(&["BAND_NAME", "BAND NAME", "BANDNAME", "波段名称"]) {
        Some(1)
    } else {
        None
    }
}

pub(super) fn set_item(items: &mut Items, name: &str, value: &str) {
    if let Some((_, previous)) = items
        .iter_mut()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
    {
        *previous = value.into();
    } else {
        items.push((name.into(), value.into()));
    }
}

pub(super) fn append_gcps(sections: &mut Vec<MetadataSection>, gcps: &[Gcp], wkt: Option<&str>) {
    if gcps.is_empty() {
        return;
    }
    let mut items = Vec::new();
    add_text(&mut items, "坐标参考系", wkt);
    for (index, point) in gcps.iter().enumerate() {
        let key = if point.id.is_empty() {
            (index + 1).to_string()
        } else {
            point.id.clone()
        };
        let mut value = format!(
            "({}, {}) → ({}, {}, {})",
            point.pixel, point.line, point.x, point.y, point.z
        );
        if !point.info.trim().is_empty() {
            value.push_str(" · ");
            value.push_str(&point.info);
        }
        items.push((key, value));
    }
    if let Some(transform) = equivalent_affine(gcps) {
        items.push(("等效仿射系数".into(), format!("{transform:?}")));
    }
    section(sections, "地面控制点 (GCP)", items);
}

fn equivalent_affine(points: &[Gcp]) -> Option<[f64; 6]> {
    if points.len() < 2
        || !points
            .iter()
            .all(|p| [p.pixel, p.line, p.x, p.y].iter().all(|v| v.is_finite()))
    {
        return None;
    }
    if let [a, b] = points {
        let dx = (b.x - a.x) / (b.pixel - a.pixel);
        let dy = (b.y - a.y) / (b.line - a.line);
        return (dx.is_finite() && dy.is_finite() && dx != 0.0 && dy != 0.0).then_some([
            a.x - dx * a.pixel,
            dx,
            0.0,
            a.y - dy * a.line,
            0.0,
            dy,
        ]);
    }
    // Center the samples before least squares so large coordinate origins do not dominate the fit.
    let count = points.len() as f64;
    let [col, row, x, y] = points.iter().fold([0.0; 4], |[c, r, x, y], p| {
        [
            c + p.pixel / count,
            r + p.line / count,
            x + p.x / count,
            y + p.y / count,
        ]
    });
    let [cc, cr, rr, cx, rx, cy, ry] =
        points
            .iter()
            .fold([0.0; 7], |[cc, cr, rr, cx, rx, cy, ry], p| {
                let (dc, dr, dx, dy) = (p.pixel - col, p.line - row, p.x - x, p.y - y);
                [
                    cc + dc * dc,
                    cr + dc * dr,
                    rr + dr * dr,
                    cx + dc * dx,
                    rx + dr * dx,
                    cy + dc * dy,
                    ry + dr * dy,
                ]
            });
    let determinant = cc * rr - cr * cr;
    if determinant <= f64::EPSILON * cc * rr {
        return None;
    }
    let (dx, sx) = (
        (rr * cx - cr * rx) / determinant,
        (cc * rx - cr * cx) / determinant,
    );
    let (sy, dy) = (
        (rr * cy - cr * ry) / determinant,
        (cc * ry - cr * cy) / determinant,
    );
    let transform = [
        x - dx * col - sx * row,
        dx,
        sx,
        y - sy * col - dy * row,
        sy,
        dy,
    ];
    let determinant = dx * dy - sx * sy;
    if determinant == 0.0 || !transform.iter().all(|value| value.is_finite()) {
        return None;
    }
    // Report an equivalent transform only when every offset is within a quarter source pixel.
    let fitted = points.iter().all(|p| {
        let (dc, dr) = (p.pixel - col, p.line - row);
        let (ex, ey) = (p.x - x - dx * dc - sx * dr, p.y - y - sy * dc - dy * dr);
        ((dy * ex - sx * ey) / determinant).abs() <= 0.25
            && ((dx * ey - sy * ex) / determinant).abs() <= 0.25
    });
    fitted.then_some(transform)
}

fn tiff_metadata(path: &Path) -> (Option<String>, Option<String>) {
    // Read the first IFD's GDAL XML tag. No strip or tile is decoded here.
    let Ok(file) = File::open(path) else {
        return (None, None);
    };
    let Ok(mut decoder) = Decoder::new(BufReader::new(file)) else {
        return (None, None);
    };
    let mut value = |tag| {
        decoder
            .get_tag_ascii_string(Tag::Unknown(tag))
            .ok()
            .map(|text| text.trim_matches('\0').trim().to_owned())
    };
    (value(42112), value(42113))
}

pub(super) fn read_tiff_world_file(path: &Path) -> Option<(PathBuf, [f64; 6])> {
    let candidates = [
        path.with_extension("tfw"),
        super::terrio_reader::appended(path, "w"),
        path.with_extension("wld"),
    ];
    candidates.into_iter().find_map(|candidate| {
        let file = File::open(&candidate).ok()?;
        let mut text = String::new();
        file.take(4096).read_to_string(&mut text).ok()?;
        let values = text
            .trim_start_matches('\u{feff}')
            .split_whitespace()
            .map(str::parse::<f64>)
            .collect::<std::result::Result<Vec<_>, _>>()
            .ok()?;
        let [dx, ry, rx, dy, x, y]: [f64; 6] = values.try_into().ok()?;
        let transform = [x - (dx + rx) * 0.5, dx, rx, y - (ry + dy) * 0.5, ry, dy];
        transform
            .iter()
            .all(|v| v.is_finite())
            .then_some((candidate, transform))
    })
}

fn read_pam(path: &Path) -> Result<XmlNode> {
    const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
    let file = File::open(path)?;
    ensure!(
        file.metadata()?.len() <= MAX_XML_BYTES,
        "PAM 元数据超过 32 MiB"
    );
    let mut text = String::new();
    file.take(MAX_XML_BYTES).read_to_string(&mut text)?;
    parse_xml(&text)
}

#[derive(Default)]
struct XmlNode {
    name: String,
    attributes: Items,
    children: Vec<Self>,
    text: String,
}

impl XmlNode {
    fn from_element(element: &BytesStart<'_>) -> Result<Self> {
        let name = element.name().as_ref().to_owned();
        let mut attributes = Vec::new();
        for attribute in element.attributes() {
            let attribute = attribute?;
            attributes.push((
                attribute.key.as_ref().into(),
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)?
                    .into_owned(),
            ));
        }
        Ok(Self {
            name,
            attributes,
            ..Self::default()
        })
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|node| node.name == name)
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|node| node.text.trim())
            .filter(|value| !value.is_empty())
    }
}

fn parse_xml(text: &str) -> Result<XmlNode> {
    let mut reader = Reader::from_str(text.trim_matches(['\0', '\u{feff}']).trim());
    let mut stack = vec![XmlNode::default()];
    loop {
        match reader.read_event()? {
            Event::Start(element) => {
                ensure!(stack.len() < 128, "XML 元数据结构过深");
                stack.push(XmlNode::from_element(&element)?);
            }
            Event::Empty(element) => stack
                .last_mut()
                .context("XML 元数据缺少根节点")?
                .children
                .push(XmlNode::from_element(&element)?),
            Event::End(_) => {
                let node = stack.pop().context("XML 元数据缺少结束节点")?;
                stack
                    .last_mut()
                    .context("XML 元数据缺少根节点")?
                    .children
                    .push(node);
            }
            Event::Text(text) => stack
                .last_mut()
                .context("XML 元数据缺少根节点")?
                .text
                .push_str(&text.xml10_content()),
            Event::CData(text) => stack
                .last_mut()
                .context("XML 元数据缺少根节点")?
                .text
                .push_str(&text.xml10_content()),
            Event::GeneralRef(reference) => {
                let node = stack.last_mut().context("XML 元数据缺少根节点")?;
                if let Some(character) = reference.resolve_char_ref()? {
                    node.text.push(character);
                } else if let Some(value) =
                    quick_xml::escape::resolve_xml_entity(reference.as_ref())
                {
                    node.text.push_str(value);
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(
        stack.len() == 1 && stack[0].children.len() == 1,
        "XML 元数据未完整闭合"
    );
    Ok(stack.remove(0).children.remove(0))
}
