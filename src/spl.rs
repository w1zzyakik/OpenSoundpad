//! Soundpad `*.spl` sound list compatibility (XML).

use std::path::{Path, PathBuf};

use crate::model::{
    parse_duration, random_hash, Hotkey, Library, PlayMode, MOD_ALT, MOD_CTRL,
    MOD_SHIFT, MOD_WIN,
};

#[derive(Default, Debug)]
pub struct ImportReport {
    pub sounds: usize,
    pub categories: usize,
    pub missing_files: usize,
}

fn resolve_url(url: &str, rel: &Path) -> PathBuf {
    let p = PathBuf::from(url);
    if p.is_absolute() || url.starts_with("http") {
        p
    } else {
        rel.join(p)
    }
}

fn sound_node(node: roxmltree::Node) -> bool {
    node.is_element() && node.tag_name().name() == "Sound"
}

fn win_mods_to_bits(mods: u32) -> u8 {
    // Windows RegisterHotKey: ALT=1, CONTROL=2, SHIFT=4, WIN=8.
    let mut out = 0u8;
    if mods & 1 != 0 {
        out |= MOD_ALT;
    }
    if mods & 2 != 0 {
        out |= MOD_CTRL;
    }
    if mods & 4 != 0 {
        out |= MOD_SHIFT;
    }
    if mods & 8 != 0 {
        out |= MOD_WIN;
    }
    out
}

fn bits_to_win_mods(bits: u8) -> u32 {
    let mut out = 0u32;
    if bits & MOD_ALT != 0 {
        out |= 1;
    }
    if bits & MOD_CTRL != 0 {
        out |= 2;
    }
    if bits & MOD_SHIFT != 0 {
        out |= 4;
    }
    if bits & MOD_WIN != 0 {
        out |= 8;
    }
    out
}

pub fn import_into(path: &Path, lib: &mut Library) -> Result<ImportReport, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let rel = root
        .attribute("rel")
        .map(PathBuf::from)
        .unwrap_or_else(|| path.parent().unwrap_or(Path::new(".")).to_path_buf());

    let mut report = ImportReport::default();

    // Direct <Sound> children are the All sounds list; category entries refer to
    // them by position.
    let sound_nodes: Vec<roxmltree::Node> = root
        .children()
        .filter(|n| sound_node(*n))
        .collect();
    let mut ids: Vec<u64> = Vec::with_capacity(sound_nodes.len());

    for node in &sound_nodes {
        let url = node.attribute("url").unwrap_or_default();
        if url.is_empty() {
            continue;
        }
        let full = resolve_url(url, &rel);
        if !full.exists() {
            report.missing_files += 1;
        }
        let title = node
            .attribute("title")
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                full.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| url.to_string())
            });
        let artist = node.attribute("artist").unwrap_or_default().to_string();
        let duration = node
            .attribute("duration")
            .map(parse_duration)
            .unwrap_or(0);
        let id = lib.add_sound(full.to_string_lossy().to_string(), title, artist, duration);
        report.sounds += 1;
        ids.push(id);

        if let Some(sound) = lib.sound_mut(id) {
            if let Some(h) = node.attribute("hash") {
                sound.hash = h.to_string();
            } else {
                sound.hash = random_hash();
            }
            if let Some(added) = node.attribute("addedOn") {
                sound.added_on = added.to_string();
            }
            if let Some(pc) = node.attribute("playCount").and_then(|v| v.parse().ok()) {
                sound.play_count = pc;
            }
            if let Some(bits) = node.attribute("volume").and_then(|v| v.parse().ok()) {
                sound.volume = bits;
            }
            if let Some(mode) = node.attribute("playMode") {
                sound.play_mode = match mode {
                    "speakers" => PlayMode::Speakers,
                    "microphone" => PlayMode::Microphone,
                    _ => PlayMode::Default,
                };
            }
            if let Some(hk) = node.attribute("hotkey").and_then(Hotkey::parse) {
                sound.hotkey = Some(hk);
            } else if let (Some(key), Some(mods)) = (
                node.attribute("hotkeyKey").and_then(|v| v.parse::<u32>().ok()),
                node.attribute("hotkeyKeyModifiers").and_then(|v| v.parse::<u32>().ok()),
            ) {
                if key > 0 {
                    sound.hotkey = Some(Hotkey::new(win_mods_to_bits(mods), key));
                }
            }
            for child in node.children().filter(|c| c.is_element()) {
                if child.tag_name().name() == "volume" {
                    if let Some(level) = child.attribute("level").and_then(|v| v.parse().ok()) {
                        sound.volume = level;
                    }
                }
            }
        }
    }

    // Categories can be nested arbitrarily deep.
    fn walk_categories(
        parent: roxmltree::Node,
        lib: &mut Library,
        ids: &[u64],
        parent_id: Option<u64>,
        report: &mut ImportReport,
    ) {
        for node in parent.children().filter(|n| n.is_element()) {
            if node.tag_name().name() != "Category" {
                continue;
            }
            let hidden = node.attribute("hidden") == Some("true");
            let is_all = node.attribute("type") == Some("1");
            if is_all {
                continue;
            }
            let name = node.attr_get("name").unwrap_or("Category");
            let icon = node.attr_get("icon").unwrap_or("folder");
            let new_id = lib.add_category(name, parent_id);
            report.categories += 1;
            if let Some(cat) = lib.categories.iter_mut().find(|c| c.id == new_id) {
                cat.icon = icon.to_string();
                cat.hidden = hidden;
                for s in node.children().filter(|n| sound_node(*n)) {
                    if let Some(idx) = s.attribute("id").and_then(|v| v.parse::<usize>().ok()) {
                        if let Some(sid) = ids.get(idx) {
                            cat.sounds.push(*sid);
                        }
                    }
                }
            }
            walk_categories(node, lib, ids, Some(new_id), report);
        }
    }

    if let Some(categories) = root
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "Categories")
    {
        walk_categories(categories, lib, &ids, None, &mut report);
    }

    // Hotbar pages.
    if let Some(hotbar) = root
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "Hotbar")
    {
        let mut pages: Vec<Vec<Option<u64>>> = Vec::new();
        for page in hotbar
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "HotbarPage")
        {
            let mut slots = vec![None; 8];
            for (i, item) in page
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "HotbarItem")
                .enumerate()
            {
                if i >= 8 {
                    break;
                }
                let idx = item
                    .attribute("soundId")
                    .or_else(|| item.attribute("id"))
                    .and_then(|v| v.parse::<usize>().ok());
                if let Some(idx) = idx {
                    slots[i] = ids.get(idx).copied();
                }
            }
            pages.push(slots);
        }
        if !pages.is_empty() {
            lib.hotbar = pages;
        }
    }

    Ok(report)
}

trait AttrGet {
    fn attr_get(&self, key: &str) -> Option<&str>;
}

impl<'a, 'input> AttrGet for roxmltree::Node<'a, 'input> {
    fn attr_get(&self, key: &str) -> Option<&str> {
        self.attribute(key)
    }
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn duration_mmss(ms: u64) -> String {
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

fn icon_name(icon: &str) -> String {
    match icon {
        "home" => "stock_icon_cat_home".to_string(),
        "folder" => "stock_icon_cat_dir".to_string(),
        "list" => "stock_icon_cat_list".to_string(),
        "star" => "stock_icon_cat_star".to_string(),
        "" => "stock_icon_cat_home".to_string(),
        other => other.to_string(),
    }
}

fn sanitize_file_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
            out.push('_');
        } else {
            out.push(c);
        }
    }
    let trimmed = out.trim().trim_end_matches('.').to_string();
    if trimmed.is_empty() {
        "sound".to_string()
    } else {
        trimmed
    }
}

/// Export the library as Soundpad-compatible `.spl`, copying the audio files
/// into `<dir>/sounds`.
pub fn export(path: &Path, lib: &Library) -> Result<usize, String> {
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let sounds_dir = dir.join("sounds");
    std::fs::create_dir_all(&sounds_dir).map_err(|e| e.to_string())?;

    // Copy files, keep a map from sound id to exported file name.
    let mut file_names: Vec<String> = Vec::with_capacity(lib.sounds.len());
    let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut copied = 0usize;
    for sound in &lib.sounds {
        let src = PathBuf::from(&sound.url);
        let ext = src
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_else(|| "mp3".to_string());
        let stem = sanitize_file_name(&sound.title);
        let mut name = format!("{stem}.{ext}");
        let mut n = 2;
        while used.contains(&name.to_lowercase()) {
            name = format!("{stem} ({n}).{ext}");
            n += 1;
        }
        used.insert(name.to_lowercase());
        if src.exists() {
            std::fs::copy(&src, sounds_dir.join(&name)).map_err(|e| e.to_string())?;
            copied += 1;
        }
        file_names.push(name);
    }

    let index_of = |id: u64| lib.sounds.iter().position(|s| s.id == id);

    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.push_str(&format!(
        "<Soundlist rel=\"{}\">\n",
        xml_escape(&sounds_dir.to_string_lossy())
    ));
    for (i, sound) in lib.sounds.iter().enumerate() {
        let hk = sound.hotkey;
        let hotkey_attr = match hk {
            Some(hk) => format!(
                " hotkey=\"{}\" hotkeyKey=\"{}\" hotkeyKeyModifiers=\"{}\"",
                xml_escape(&hk.display()),
                hk.vk,
                bits_to_win_mods(hk.modifiers)
            ),
            None => String::new(),
        };
        xml.push_str(&format!(
            "  <Sound hash=\"{}\" url=\"{}\" artist=\"{}\" title=\"{}\" duration=\"{}\" addedOn=\"{}\" playCount=\"{}\"{}>\n",
            xml_escape(&sound.hash),
            xml_escape(&file_names[i]),
            xml_escape(&sound.artist),
            xml_escape(&sound.title),
            duration_mmss(sound.duration_ms),
            xml_escape(&sound.added_on),
            sound.play_count,
            hotkey_attr
        ));
        if sound.volume != 100 {
            xml.push_str(&format!("    <volume level=\"{}\"/>\n", sound.volume));
        }
        xml.push_str("  </Sound>\n");
    }
    xml.push_str("  <Categories>\n");
    xml.push_str("    <Category type=\"1\" icon=\"stock_icon_cat_list\" hidden=\"true\"/>\n");
    for cat in &lib.categories {
        let hidden_attr = if cat.hidden { " hidden=\"true\"" } else { "" };
        xml.push_str(&format!(
            "    <Category name=\"{}\" icon=\"{}\"{}>\n",
            xml_escape(&cat.name),
            xml_escape(&icon_name(&cat.icon)),
            hidden_attr
        ));
        for sid in &cat.sounds {
            if let Some(idx) = index_of(*sid) {
                xml.push_str(&format!("      <Sound id=\"{idx}\"/>\n"));
            }
        }
        xml.push_str("    </Category>\n");
    }
    xml.push_str("  </Categories>\n");
    xml.push_str("  <Hotbar>\n");
    if lib.hotbar.is_empty() {
        xml.push_str("    <HotbarPage/>\n");
    } else {
        for page in &lib.hotbar {
            xml.push_str("    <HotbarPage>\n");
            for slot in page {
                if let Some(sid) = slot {
                    if let Some(idx) = index_of(*sid) {
                        xml.push_str(&format!("      <HotbarItem soundId=\"{idx}\"/>\n"));
                    }
                }
            }
            xml.push_str("    </HotbarPage>\n");
        }
    }
    xml.push_str("  </Hotbar>\n</Soundlist>\n");

    std::fs::write(path, xml).map_err(|e| e.to_string())?;
    Ok(copied)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spl_round_trip_keeps_sounds_and_categories() {
        let dir = std::env::temp_dir().join(format!("osp-spl-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("voice.wav");
        std::fs::write(&wav, b"RIFF0000WAVE").unwrap();

        let mut lib = Library::default();
        let sound_id = lib.add_sound(wav.to_string_lossy().into(), "Hello".into(), "Me".into(), 1234);
        lib.categories[0].sounds.push(sound_id);

        let spl_path = dir.join("list.spl");
        assert_eq!(export(&spl_path, &lib).unwrap(), 1);

        let mut imported = Library::default();
        let report = import_into(&spl_path, &mut imported).unwrap();
        assert_eq!(report.sounds, 1);
        assert_eq!(report.missing_files, 0);
        assert_eq!(imported.sounds[0].title, "Hello");
        assert_eq!(imported.sounds[0].duration_ms, 1000);
        assert!(std::path::Path::new(&imported.sounds[0].url).exists());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imports_a_real_soundpad_library_when_present() {
        let path = match dirs::data_dir() {
            Some(d) => d.join("Leppsoft").join("soundlist.spl"),
            None => return,
        };
        if !path.exists() {
            return;
        }
        let mut lib = Library::default();
        let report = import_into(&path, &mut lib).unwrap();
        assert!(report.sounds > 0, "no sounds parsed");
        assert!(!lib.categories.is_empty());
    }
}