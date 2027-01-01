use serde::{Serialize, Deserialize};
use chrono::Utc;

const SPEAKER_MARKER_PREFIX: &str = "[[speaker:";
const SPEAKER_MARKER_SUFFIX: &str = "]]";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Dialogue {
    pub speaker: String,
    pub content: Option<String>,
    pub timestamp: i64,
}
impl Dialogue {
    pub fn new(speaker: String, content: Option<String>) -> Self {
        Self {
            speaker,
            content,
            timestamp: Utc::now().timestamp_millis(),
        }
    }
}

fn parse_speaker_marker(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with(SPEAKER_MARKER_PREFIX) || !trimmed.ends_with(SPEAKER_MARKER_SUFFIX) {
        return None;
    }
    let inner = &trimmed[SPEAKER_MARKER_PREFIX.len()..trimmed.len() - SPEAKER_MARKER_SUFFIX.len()];
    let name = inner.trim();
    if name.is_empty() {
        return None;
    }
    Some(normalize_speaker(name))
}

fn normalize_speaker(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "Narrator".to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "narrator" || lower == "system" || lower == "player" || trimmed == "旁白" {
        "Narrator".to_string()
    } else {
        trimmed.to_string()
    }
}

fn looks_like_partial_marker(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with(SPEAKER_MARKER_PREFIX) {
        return !trimmed.ends_with(SPEAKER_MARKER_SUFFIX);
    }
    SPEAKER_MARKER_PREFIX.starts_with(trimmed)
}

/// Split streamed assistant text into speaker-attributed dialogue entries.
///
/// Plain text belongs to the narrator. A line containing only `[[speaker:Name]]`
/// switches the speaker for the following lines until the next marker.
/// Incomplete marker lines are ignored while streaming.
pub fn parse_dialogue_segments(text: &str, timestamp: i64) -> Vec<Dialogue> {
    let mut entries = Vec::new();
    let mut speaker = "Narrator".to_string();
    let mut current = String::new();

    let flush = |speaker: &str, current: &mut String, entries: &mut Vec<Dialogue>| {
        let content = current.trim();
        if !content.is_empty() {
            entries.push(Dialogue {
                speaker: speaker.to_string(),
                content: Some(content.to_string()),
                timestamp,
            });
        }
        current.clear();
    };

    for raw_line in text.split_inclusive('\n') {
        let (line, has_newline) = match raw_line.strip_suffix('\n') {
            Some(line) => (line.strip_suffix('\r').unwrap_or(line), true),
            None => (raw_line, false),
        };

        if has_newline {
            if let Some(next_speaker) = parse_speaker_marker(line) {
                flush(&speaker, &mut current, &mut entries);
                speaker = next_speaker;
            } else {
                current.push_str(line);
                current.push('\n');
            }
        } else if looks_like_partial_marker(line) {
            // Hide an incomplete marker until the rest of the line arrives.
        } else if let Some(next_speaker) = parse_speaker_marker(line) {
            flush(&speaker, &mut current, &mut entries);
            speaker = next_speaker;
        } else {
            current.push_str(line);
        }
    }

    flush(&speaker, &mut current, &mut entries);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_narrator() {
        let entries = parse_dialogue_segments("潮水退去。\n\n她轻轻叹气。", 1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].speaker, "Narrator");
        assert_eq!(entries[0].content.as_deref(), Some("潮水退去。\n\n她轻轻叹气。"));
    }

    #[test]
    fn speaker_markers_split_entries_and_narrator_can_resume() {
        let text = "她转过身。\n[[speaker:米拉]]\n“止血膏？八个铜子一份。”\n[[speaker:Narrator]]\n陶罐被推过柜台。";
        let entries = parse_dialogue_segments(text, 1);
        let speakers: Vec<&str> = entries.iter().map(|entry| entry.speaker.as_str()).collect();
        assert_eq!(speakers, vec!["Narrator", "米拉", "Narrator"]);
        assert_eq!(entries[0].content.as_deref(), Some("她转过身。"));
        assert_eq!(entries[1].content.as_deref(), Some("“止血膏？八个铜子一份。”"));
        assert_eq!(entries[2].content.as_deref(), Some("陶罐被推过柜台。"));
    }

    #[test]
    fn reserved_speakers_fall_back_to_narrator() {
        let text = "[[speaker:System]]\n系统消息不应该伪造。\n[[speaker:Player]]\n玩家对白。";
        let entries = parse_dialogue_segments(text, 1);
        assert!(entries.iter().all(|entry| entry.speaker == "Narrator"));
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn incomplete_speaker_marker_is_hidden_while_streaming() {
        let entries = parse_dialogue_segments("旁白开始\n[[speaker:米", 1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].speaker, "Narrator");
        assert_eq!(entries[0].content.as_deref(), Some("旁白开始"));
    }
}
