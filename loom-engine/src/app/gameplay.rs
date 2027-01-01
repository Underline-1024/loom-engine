use std::sync::Arc;
use std::time::Instant;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListItem, Paragraph, ListState},
    Frame,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::{mpsc::UnboundedSender, watch};
use ratatui_textarea::TextArea;
use unicode_width::UnicodeWidthChar;
use crate::{actor::Stat, llm::{Narrator, StreamCancelled, StreamUpdate}, save::SaveData};
use crate::story::{Dialogue, parse_dialogue_segments};
use crate::llm::tool::builtin_tools::save_data;
use super::{App, AppEvent, Route};

const OUTPUT_PROTOCOL_REMINDER: &str = "[OUTPUT PROTOCOL - MANDATORY]\n\
- The final assistant message is Narrator-only prose. Do NOT put any character speech in it, quoted or blockquoted.\n\
- Before the final message, call add_dialogue(speaker, content) once for EVERY spoken line by an NPC or named character.\n\
- Use the character's exact name as speaker. Never use Narrator, System, or Player.\n\
- The player's own words are recorded automatically; never write dialogue for the player.";

fn wrap_text_lines_owned(text: Text<'_>, max_width: u16) -> Vec<Line<'static>> {
    let mut wrapped_lines = Vec::new();
    let max_width = max_width.max(1) as usize;

    for line in text.lines {
        let mut current_spans: Vec<Span<'static>> = Vec::new();
        let mut current_width = 0;

        for span in line.spans {
            let style = span.style;
            // 直接转为 String，方便后续切片和缓存
            let content = span.content.into_owned(); 
            
            let mut start_idx = 0;
            for (i, c) in content.char_indices() {
                let c_width = UnicodeWidthChar::width(c).unwrap_or(0);
                
                if current_width > 0 && current_width + c_width > max_width {
                    if start_idx < i {
                        let slice = content[start_idx..i].to_string();
                        current_spans.push(Span::styled(slice, style));
                    }
                    wrapped_lines.push(Line::from(current_spans));
                    current_spans = Vec::new();
                    current_width = 0;
                    start_idx = i;
                }
                current_width += c_width;
            }
            
            if start_idx < content.len() {
                let slice = content[start_idx..].to_string();
                current_spans.push(Span::styled(slice, style));
            }
        }
        wrapped_lines.push(Line::from(current_spans));
    }
    wrapped_lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Stats,
    Tags,
    Inventory,
    Dialogue,
}

#[derive(Debug)]
pub struct GameplayState {
    pub selected_save_data: Option<SaveData>,
    pub input: TextArea<'static>,
    pub is_editing: bool,
    pub selected_column: ColumnType,
    pub is_processing: bool,
    pub is_loading: bool,
    /// Text received for the in-flight response; shown as a temporary dialogue entry.
    pub streaming_text: String,
    /// Human-readable status for the current tool call / generation phase.
    pub tool_status: Option<String>,
    pub processing_started_at: Option<Instant>,
    /// Timestamp used for the temporary streaming dialogue entry.
    pub streaming_timestamp: i64,
    /// Sender used to cooperatively cancel the in-flight generation.
    pub cancel_generation: Option<watch::Sender<bool>>,
    /// Whether new content should keep the dialogue view pinned to the bottom.
    pub auto_follow: bool,
    
    // 列表状态管理（自动处理高亮与滚动）
    pub stats_state: ListState,
    pub tags_state: ListState,
    pub inventory_state: ListState,
    pub dialogue_scroll_offset: usize,
    pub list_scroll_offset: usize,
    pub last_rendered_dialogue_count: Option<usize>,

    pub cached_dialogue_lines: Vec<Line<'static>>,
    pub last_known_dialogue_count: usize,
    pub last_known_width: u16,
}

impl Default for GameplayState {
    fn default() -> Self {
        let mut ta = TextArea::default();
        ta.set_cursor_line_style(Style::default());
        
        Self {
            selected_save_data: None,
            input: ta,
            is_editing: false,
            selected_column: ColumnType::Stats,
            is_processing: false,
            is_loading: false,
            streaming_text: String::new(),
            tool_status: None,
            processing_started_at: None,
            streaming_timestamp: 0,
            cancel_generation: None,
            auto_follow: true,
            stats_state: ListState::default(),
            tags_state: ListState::default(),
            inventory_state: ListState::default(),
            dialogue_scroll_offset: usize::MAX, 
            list_scroll_offset: 0,
            last_rendered_dialogue_count: None,
            cached_dialogue_lines: Vec::new(),
            last_known_dialogue_count: 0,
            last_known_width: 0,
        }
    }
}

impl GameplayState {
    pub fn new(save_data: SaveData) -> Self {
        let dialogue_count = save_data.history.len();
        let mut ta = TextArea::default();
        ta.set_cursor_line_style(Style::default());
        
        Self {
            selected_save_data: Some(save_data),
            input: ta,
            is_editing: false,
            selected_column: ColumnType::Stats,
            is_processing: false,
            is_loading: false,
            streaming_text: String::new(),
            tool_status: None,
            processing_started_at: None,
            streaming_timestamp: 0,
            cancel_generation: None,
            auto_follow: true,
            stats_state: ListState::default(),
            tags_state: ListState::default(),
            inventory_state: ListState::default(),
            dialogue_scroll_offset: usize::MAX, 
            list_scroll_offset: 0,
            last_rendered_dialogue_count: Some(dialogue_count),
            cached_dialogue_lines: Vec::new(),
            last_known_dialogue_count: 0,
            last_known_width: 0,
        }
    }
}

fn process_list_item_text(full_text: &str, max_width: usize, is_highlighted: bool, scroll_offset: &mut usize) -> String {
    let char_count = full_text.chars().count();
    if char_count <= max_width {
        if is_highlighted {
            *scroll_offset = 0; // 文本够短，无需滚动，重置偏移量
        }
        return full_text.to_string();
    }
    
    if is_highlighted {
        let max_scroll = char_count.saturating_sub(max_width);
        if *scroll_offset > max_scroll {
            *scroll_offset = max_scroll; // 🌟 限制最大滚动量，防止无效按键堆积
        }
        full_text.chars().skip(*scroll_offset).take(max_width).collect()
    } else {
        // 未选中的项，始终从行首开始截断（保持行首对齐）
        full_text.chars().take(max_width).collect()
    }
}

fn dialogue_lines(dialogue: &Dialogue, width: u16) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let width = width.max(1);

    let timestamp = chrono::DateTime::from_timestamp_millis(dialogue.timestamp)
        .map(|dt| dt.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| dialogue.timestamp.to_string());

    let (speaker_style, speaker_prefix) = match dialogue.speaker.as_str() {
        "Narrator" => (Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD), "📖"),
        "Player" => (Style::default().fg(Color::Green).add_modifier(Modifier::BOLD), "👤"),
        "System" => (Style::default().fg(Color::Red), "⚙️"),
        _ => (Style::default().fg(Color::Cyan), "💬"),
    };

    let prefix_str = format!("[{}] {} {}: ", timestamp, speaker_prefix, dialogue.speaker);
    let content_str = dialogue.content.as_deref().unwrap_or("");

    lines.push(Line::from(vec![Span::styled(prefix_str, speaker_style)]));
    let markdown_text = tui_markdown::from_str(content_str);
    lines.extend(wrap_text_lines_owned(markdown_text, width));
    lines.push(Line::from(""));
    lines
}

impl App {
    pub fn render_gameplay(&mut self, frame: &mut Frame, area: Rect) {
        // State is synchronised from the global save data on LLM/tool events instead of on every
        // frame. This keeps idle redraws cheap even for long dialogue histories.
        let input_height = match &self.route {
            Route::Gameplay(s) if s.is_editing && !s.is_processing => {
                ((s.input.lines().len() as u16) + 2).clamp(3, 7)
            }
            _ => 3,
        };

        let (save_data_opt, mut stats_state, mut tags_state, mut inv_state, mut dialogue_scroll, mut list_scroll_offset, selected_col) = match &mut self.route {
            Route::Gameplay(s) => (
                s.selected_save_data.take(),
                std::mem::take(&mut s.stats_state),
                std::mem::take(&mut s.tags_state),
                std::mem::take(&mut s.inventory_state),
                s.dialogue_scroll_offset,
                s.list_scroll_offset,
                s.selected_column
            ),
            _ => return,
        };

        let save_data = match &save_data_opt {
            Some(d) => d,
            None => {
                let error_text = "No save data loaded. Please load a save file.";
                let paragraph = Paragraph::new(error_text)
                    .style(Style::default().fg(Color::Yellow))
                    .block(Block::default().borders(Borders::ALL));
                frame.render_widget(paragraph, area);
                if let Route::Gameplay(s) = &mut self.route { s.selected_save_data = save_data_opt; }
                return;
            }
        };

        let outer_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::White))
            .title(" Gameplay ")
            .title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        
        let inner_area = outer_block.inner(area);
        frame.render_widget(outer_block, area);
        
        let main_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(8), Constraint::Length(input_height), Constraint::Length(1)])
            .split(inner_area);
        
        let top_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(main_chunks[0]);
        
        let left_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(40), Constraint::Percentage(30), Constraint::Percentage(30)])
            .split(top_chunks[0]);
        
        if let Route::Gameplay(s) = &mut self.route {
            Self::render_numeric_stats(save_data, frame, left_chunks[0], &mut stats_state, selected_col == ColumnType::Stats, &mut list_scroll_offset);
            Self::render_tag_stats(save_data, frame, left_chunks[1], &mut tags_state, selected_col == ColumnType::Tags, &mut list_scroll_offset);
            Self::render_inventory(save_data, frame, left_chunks[2], &mut inv_state, selected_col == ColumnType::Inventory, &mut list_scroll_offset);
            Self::render_dialogue_history(save_data, frame, top_chunks[1], &mut dialogue_scroll, selected_col == ColumnType::Dialogue, s);

            s.selected_save_data = save_data_opt;
            s.stats_state = stats_state;
            s.tags_state = tags_state;
            s.inventory_state = inv_state;
            s.dialogue_scroll_offset = dialogue_scroll;
            s.list_scroll_offset = list_scroll_offset;
            Self::render_input_area(frame, main_chunks[1], s);
        }
        let (is_processing, is_editing) = match &self.route {
            Route::Gameplay(s) => (s.is_processing, s.is_editing),
            _ => (false, false),
        };
        Self::render_help_bar(frame, main_chunks[2], is_processing, is_editing);
    }

    fn render_numeric_stats(
        save_data: &SaveData, frame: &mut Frame, area: Rect, list_state: &mut ListState, is_selected: bool, scroll_offset: &mut usize
    ) {
        let stats: Vec<(&String, &Stat)> = save_data.stats.iter().filter(|(_, stat)| matches!(stat, Stat::Numeric(_))).collect();
        let border_style = if is_selected { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(Color::DarkGray) };
        
        let block = Block::default().borders(Borders::ALL).border_style(border_style).title(" Stats ").title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        let content_area = block.inner(area);
        frame.render_widget(block, area);
        
        if stats.is_empty() {
            frame.render_widget(Paragraph::new("No numeric stats").style(Style::default().fg(Color::DarkGray)), content_area);
            return;
        }
        
        let max_width = content_area.width.saturating_sub(1) as usize;
        let items: Vec<ListItem> = stats.iter().enumerate().map(|(index, (name, stat))| {
            if let Stat::Numeric(lim) = stat {
                let current = *lim.value(); let max = *lim.max();
                let percentage = if max > 0 { (current as f64 / max as f64 * 100.0) as u16 } else { 0 };
                let bar_width = content_area.width.saturating_sub(6).min(30) as usize;
                let filled = (bar_width as f64 * percentage as f64 / 100.0) as usize;
                let bar = if bar_width > 0 && percentage > 0 { format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled)) } else { String::new() };
                let full_text = if !bar.is_empty() { format!("{}: {}/{} {}", name, current, max, bar) } else { format!("{}: {}/{}", name, current, max) };
                let color = if percentage > 70 { Color::Green } else if percentage > 40 { Color::Yellow } else { Color::Red };
                
                let is_highlighted = is_selected && list_state.selected() == Some(index);
                let display_text = process_list_item_text(&full_text, max_width, is_highlighted, scroll_offset);
                
                ListItem::new(Line::from(vec![Span::styled(display_text, Style::default().fg(color))]))
            } else { ListItem::new("") }
        }).collect();
        
        frame.render_stateful_widget(List::new(items).highlight_style(Style::default().add_modifier(Modifier::BOLD).fg(Color::Yellow)), content_area, list_state);
    }

    fn render_tag_stats(
        save_data: &SaveData, frame: &mut Frame, area: Rect, list_state: &mut ListState, is_selected: bool, scroll_offset: &mut usize
    ) {
        let tags: Vec<(&String, &Stat)> = save_data.stats.iter().filter(|(_, stat)| matches!(stat, Stat::Tag)).collect();
        let border_style = if is_selected { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(Color::DarkGray) };
        
        let block = Block::default().borders(Borders::ALL).border_style(border_style).title(" Tags ").title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        let content_area = block.inner(area);
        frame.render_widget(block, area);
        
        if tags.is_empty() {
            frame.render_widget(Paragraph::new("No tags").style(Style::default().fg(Color::DarkGray)), content_area);
            return;
        }
        
        let max_width = content_area.width.saturating_sub(1) as usize;
        let items: Vec<ListItem> = tags.iter().enumerate().map(|(index, (name, _))| {
            let full_text = format!("• {}", name);
            let is_highlighted = is_selected && list_state.selected() == Some(index);
            let display_text = process_list_item_text(&full_text, max_width, is_highlighted, scroll_offset);
            ListItem::new(Line::from(vec![Span::styled(display_text, Style::default().fg(Color::Cyan))]))
        }).collect();
        
        frame.render_stateful_widget(List::new(items).highlight_style(Style::default().add_modifier(Modifier::BOLD).fg(Color::Yellow)), content_area, list_state);
    }

    fn render_inventory(
        save_data: &SaveData, frame: &mut Frame, area: Rect, list_state: &mut ListState, is_selected: bool, scroll_offset: &mut usize
    ) {
        let inventory: Vec<(&String, &u64)> = save_data.inventory.iter().collect();
        let border_style = if is_selected { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(Color::DarkGray) };
        
        let block = Block::default().borders(Borders::ALL).border_style(border_style).title(" Inventory ").title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        let content_area = block.inner(area);
        frame.render_widget(block, area);
        
        if inventory.is_empty() {
            frame.render_widget(Paragraph::new("Inventory empty").style(Style::default().fg(Color::DarkGray)), content_area);
            return;
        }
        
        let max_width = content_area.width.saturating_sub(1) as usize;
        let items: Vec<ListItem> = inventory.iter().enumerate().map(|(index, (name, count))| {
            let full_text = if **count > 1 { format!("{} ×{}", name, count) } else { name.to_string() };
            let is_highlighted = is_selected && list_state.selected() == Some(index);
            let display_text = process_list_item_text(&full_text, max_width, is_highlighted, scroll_offset);
            ListItem::new(Line::from(vec![Span::styled(display_text, Style::default().fg(Color::Yellow))]))
        }).collect();
        
        frame.render_stateful_widget(List::new(items).highlight_style(Style::default().add_modifier(Modifier::BOLD).fg(Color::Yellow)), content_area, list_state);
    }

    fn render_dialogue_history(
        save_data: &SaveData, frame: &mut Frame, area: Rect, scroll_offset: &mut usize, is_selected: bool, state: &mut GameplayState
    ) {
        let history = &save_data.history;
        let border_style = if is_selected { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(Color::DarkGray) };
        
        let block = Block::default().borders(Borders::ALL).border_style(border_style).title(" Dialogue History ").title_style(Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        let content_area = block.inner(area);
        frame.render_widget(block, area);
        
        if history.is_empty() && state.streaming_text.is_empty() {
            frame.render_widget(Paragraph::new("No dialogue history").style(Style::default().fg(Color::DarkGray)), content_area);
            return;
        }
        
        let width = content_area.width.max(1);
        let history_len = history.len();
        
        // 只有在已提交对话数量改变，或者窗口宽度改变时，才重新解析 Markdown 和折行。
        // 流式尾段单独构建，避免每个 token 都重排整段历史。
        if history_len != state.last_known_dialogue_count
            || width != state.last_known_width
        {
            let mut new_lines: Vec<Line<'static>> = Vec::new();
            for dialogue in history {
                new_lines.extend(dialogue_lines(dialogue, width));
            }
            state.cached_dialogue_lines = new_lines;
            state.last_known_dialogue_count = history_len;
            state.last_known_width = width;
        }

        let mut all_lines = state.cached_dialogue_lines.clone();

        // 将正在生成的文本按说话人标记拆分为临时条目，并在末尾显示光标。
        if !state.streaming_text.is_empty() {
            let timestamp = if state.streaming_timestamp > 0 {
                state.streaming_timestamp
            } else {
                chrono::Utc::now().timestamp_millis()
            };
            let mut tail: Vec<Line<'static>> = Vec::new();
            for entry in parse_dialogue_segments(&state.streaming_text, timestamp) {
                tail.extend(dialogue_lines(&entry, width));
            }
            if let Some(last_content_line) = tail.iter_mut().rev().find(|line| !line.spans.is_empty()) {
                last_content_line.spans.push(Span::styled("▌", Style::default().fg(Color::Cyan)));
            }
            all_lines.extend(tail);
        }

        // 计算最大滚动量（1 个 Line 严格等于 1 个视觉行），并防止 u16 溢出。
        let max_scroll = all_lines
            .len()
            .saturating_sub(content_area.height as usize)
            .min(u16::MAX as usize);
        if *scroll_offset > max_scroll {
            *scroll_offset = max_scroll;
        }

        let paragraph = Paragraph::new(Text::from(all_lines))
            .scroll((*scroll_offset as u16, 0));
        frame.render_widget(paragraph, content_area);
    }

    // 🌟 更新为接收 &mut GameplayState 并渲染 TextArea
    fn render_input_area(frame: &mut Frame, area: Rect, gameplay_state: &mut GameplayState) {
        let block = Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(Color::Gray));
            
        if gameplay_state.is_editing && !gameplay_state.is_processing {
            gameplay_state.input.set_block(block);
            gameplay_state.input.set_style(Style::default().fg(Color::White));
            frame.render_widget(&gameplay_state.input, area);
        } else if gameplay_state.is_processing {
            const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            let elapsed = gameplay_state
                .processing_started_at
                .map(|started| started.elapsed())
                .unwrap_or_default();
            let frame_idx = (elapsed.as_millis() / 100) as usize % SPINNER.len();
            let status = gameplay_state
                .tool_status
                .as_deref()
                .unwrap_or("Waiting for the model");
            let input_text = format!(
                "> {} {} — {:.1}s  (Esc / Ctrl+C to cancel)",
                SPINNER[frame_idx],
                status,
                elapsed.as_secs_f64()
            );
            let style = Style::default().fg(Color::Yellow);
            let paragraph = Paragraph::new(input_text).style(style).block(block);
            frame.render_widget(paragraph, area);
        } else {
            let input_text = "> [Press Enter to input]";
            let style = Style::default().fg(Color::DarkGray);
            let paragraph = Paragraph::new(input_text).style(style).block(block);
            frame.render_widget(paragraph, area);
        }
    }

    fn render_help_bar(frame: &mut Frame, area: Rect, is_processing: bool, is_editing: bool) {
        let help_text = if is_processing {
            "Generating... | Esc / Ctrl+C: Cancel | ↑↓: Scroll history | Tab: Switch panel"
        } else if is_editing {
            "Enter: Send | Alt+Enter / Ctrl+O: Newline | Paste: Multi-line | Esc: Cancel input"
        } else {
            "Enter: Input | Tab: Switch panel | ↑↓: Scroll / select | ←→: View long text | Home/End: Top/Bottom | Esc: Back"
        };
        let paragraph = Paragraph::new(help_text)
            .style(Style::default().fg(Color::DarkGray))
            .block(Block::default().borders(Borders::TOP).border_style(Style::default().fg(Color::Gray)));
        frame.render_widget(paragraph, area);
    }

    pub async fn handle_gameplay_input(&mut self, event: KeyEvent, narrator: Arc<Narrator>, tx: UnboundedSender<AppEvent>) {
        match &mut self.route {
            Route::Gameplay(state) => {
                // Cancel an in-flight generation without discarding the text already shown.
                if state.is_processing
                    && (event.code == KeyCode::Esc
                        || (event.code == KeyCode::Char('c')
                            && event.modifiers.contains(KeyModifiers::CONTROL)))
                {
                    if let Some(cancel) = &state.cancel_generation {
                        let _ = cancel.send(true);
                        state.tool_status = Some("Cancelling...".to_string());
                    }
                    return;
                }

                // Esc while typing should leave the input box, not the whole Gameplay page.
                if state.is_editing && event.code == KeyCode::Esc {
                    state.is_editing = false;
                    let mut empty_ta = TextArea::default();
                    empty_ta.set_cursor_line_style(Style::default());
                    std::mem::swap(&mut state.input, &mut empty_ta);
                    return;
                }

                match event.code {
                    KeyCode::Tab => {
                        state.is_editing = false; 
                        state.list_scroll_offset = 0;
                        state.selected_column = match state.selected_column {
                            ColumnType::Stats => ColumnType::Tags,
                            ColumnType::Tags => ColumnType::Inventory,
                            ColumnType::Inventory => ColumnType::Dialogue,
                            ColumnType::Dialogue => ColumnType::Stats,
                        };
                        match state.selected_column {
                            ColumnType::Stats if state.stats_state.selected().is_none() => state.stats_state.select(Some(0)),
                            ColumnType::Tags if state.tags_state.selected().is_none() => state.tags_state.select(Some(0)),
                            ColumnType::Inventory if state.inventory_state.selected().is_none() => state.inventory_state.select(Some(0)),
                            _ => {}
                        }
                        return;
                    },
                    _ => {},
                }

                if state.is_editing && !state.is_processing {
                    self.handle_editing_input(event, narrator, tx).await;
                } else {
                    self.handle_navigation_input(event);
                }
            },
            _ => {},
        }
    }

    async fn handle_editing_input(&mut self, event: KeyEvent, narrator: Arc<Narrator>, tx: UnboundedSender<AppEvent>) {
        let (input, should_process) = {
            if let Route::Gameplay(state) = &mut self.route {
                let is_submit = event.code == KeyCode::Enter && event.modifiers.is_empty();

                let is_newline_intent =
                    (event.code == KeyCode::Enter && event.modifiers.contains(KeyModifiers::ALT))
                    || (event.code == KeyCode::Char('o') && event.modifiers.contains(KeyModifiers::CONTROL));

                if is_submit {
                    let text = state.input.lines().join("\n");
                    if !text.trim().is_empty() && !state.is_processing {
                        state.is_editing = false;
                        let mut empty_ta = TextArea::default();
                        empty_ta.set_cursor_line_style(Style::default());
                        std::mem::swap(&mut state.input, &mut empty_ta);
                        (text, true)
                    } else {
                        (String::new(), false)
                    }
                } else if is_newline_intent {
                    state.input.insert_newline();
                    (String::new(), false)
                } else {
                    state.input.input(event);
                    (String::new(), false)
                }
            } else { (String::new(), false) }
        };

        if should_process && !input.is_empty() {
            if input.starts_with('/') {
                self.handle_command(&input).await;
            } else {
                self.handle_player_input(&input, narrator, tx).await;
            }
        }
    }

    async fn handle_command(&mut self, command: &str) {
        match command {
            "/help" => self.show_help_message(),
            "/save" => self.save_game().await,
            "/load" => self.load_game().await,
            "/quit" => self.route = Route::MainMenu,
            _ => self.add_dialogue("System", format!("Unknown command: {}", command)),
        }
    }
    
    async fn handle_player_input(&mut self, input: &str, narrator: Arc<Narrator>, tx: UnboundedSender<AppEvent>) {
        let (history_clone, cancel_rx) = {
            let data = save_data();
            let mut guard = data.lock().unwrap();
            let dialogue = Dialogue::new("Player".to_string(), Some(input.to_string()));
            guard.history.push(dialogue.clone());
            let history_len = guard.history.len();
            let (cancel_tx, cancel_rx) = watch::channel(false);
            if let Route::Gameplay(state) = &mut self.route {
                if let Some(save_data) = &mut state.selected_save_data {
                    save_data.history.push(dialogue);
                }
                state.is_processing = true;
                state.streaming_text.clear();
                state.tool_status = Some("Connecting to the model...".to_string());
                state.processing_started_at = Some(Instant::now());
                state.streaming_timestamp = chrono::Utc::now().timestamp_millis();
                state.cancel_generation = Some(cancel_tx);
                state.auto_follow = true;
                state.dialogue_scroll_offset = usize::MAX;
                state.last_rendered_dialogue_count = Some(history_len);
            }
            (guard.raw_history.clone(), cancel_rx)
        };

        let narrator_clone = narrator.clone();
        let model_prompt = format!("{}\n\n[PLAYER INPUT]\n{}", OUTPUT_PROTOCOL_REMINDER, input);
        let update_tx = tx.clone();

        tokio::spawn(async move {
            let mut history = history_clone;
            let mut on_update = move |update: StreamUpdate| {
                let event = match update {
                    StreamUpdate::Text(text) => AppEvent::LlmChunk(text),
                    StreamUpdate::ToolCall { name } => AppEvent::LlmToolCall(name),
                    StreamUpdate::ToolResult { name } => AppEvent::LlmToolResult(name),
                };
                let _ = update_tx.send(event);
            };
            let result = narrator_clone
                .stream_narrate(&model_prompt, &mut history, &mut on_update, Some(cancel_rx))
                .await;

            {
                let data = save_data();
                if let Ok(mut guard) = data.lock() {
                    guard.raw_history = history;
                }
            }

            match result {
                Ok(response) => {
                    let _ = tx.send(AppEvent::LlmResponse(response));
                }
                Err(e) if e.is::<StreamCancelled>() => {
                    let _ = tx.send(AppEvent::LlmCancelled);
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::LlmError(format!("{:#}", e)));
                }
            }
        });
    }

    pub fn add_dialogue(&mut self, speaker: &str, content: String) {
        if let Route::Gameplay(state) = &mut self.route {
            let dialogue = Dialogue::new(speaker.to_string(), Some(content));
            {
                let data = save_data();
                if let Ok(mut guard) = data.lock() {
                    guard.history.push(dialogue.clone());
                    state.last_rendered_dialogue_count = Some(guard.history.len());
                }
            }
            if let Some(save_data) = &mut state.selected_save_data {
                save_data.history.push(dialogue);
                state.dialogue_scroll_offset = usize::MAX;
            }
        }
    }

    fn show_help_message(&mut self) {
        let help_text = vec![
            "Available commands:".to_string(), "  /help  - Show this help message".to_string(),
            "  /save  - Save current game".to_string(), "  /load  - Load saved game".to_string(),
            "  /quit  - Return to main menu".to_string(), "".to_string(),
            "Controls:".to_string(), "  Enter - Start typing / Send".to_string(),
            "  ↑/↓   - Scroll or select".to_string(), "  ←/→   - View long text".to_string(),
            "  Home/End - Jump to top/bottom of dialogue".to_string(),
            "  Esc / Ctrl+C - Cancel generation while the model is responding".to_string(),
            "  Tab   - Switch columns".to_string(),
            "  Esc   - Back to previous screen".to_string(),
        ].join("\n");
        self.add_dialogue("System", help_text);
    }

    async fn save_game(&mut self) {
        let Some(save_meta_id) = self.selected_save_meta_id else {
            self.add_dialogue("System", "Save failed: no save is selected.".to_string());
            return;
        };
        let project = match self.get_mut_project() {
            Ok(project) => project.clone(),
            Err(e) => {
                self.add_dialogue("System", format!("Save failed: {:#}", e));
                return;
            }
        };
        let mut meta = match project.load_save_meta(save_meta_id) {
            Ok(meta) => meta,
            Err(e) => {
                self.add_dialogue("System", format!("Save failed: {:#}", e));
                return;
            }
        };

        match project.save(true, Some(&mut meta), None, None).await {
            Ok(new_meta) => {
                // The overwrite operation assigns a new timestamp/filename.
                self.selected_save_meta_id = Some(new_meta.timestamp);
                if let Ok(guard) = save_data().lock() {
                    if let Route::Gameplay(state) = &mut self.route {
                        state.selected_save_data = Some(guard.clone());
                    }
                }
                self.add_dialogue("System", "Game saved successfully!".to_string());
            }
            Err(e) => {
                self.add_dialogue("System", format!("Save failed: {:#}", e));
            }
        }
    }

    async fn load_game(&mut self) {
        let Some(save_meta_id) = self.selected_save_meta_id else {
            self.add_dialogue("System", "Load failed: no save is selected.".to_string());
            return;
        };
        let project = match self.get_mut_project() {
            Ok(project) => project.clone(),
            Err(e) => {
                self.add_dialogue("System", format!("Load failed: {:#}", e));
                return;
            }
        };
        match project.load_save(save_meta_id) {
            Ok(loaded) => {
                {
                    let data = save_data();
                    let mut guard = data.lock().unwrap();
                    *guard = loaded.clone();
                }
                if let Route::Gameplay(state) = &mut self.route {
                    state.last_rendered_dialogue_count = Some(loaded.history.len());
                    state.selected_save_data = Some(loaded);
                    state.cached_dialogue_lines.clear();
                    state.last_known_width = 0;
                    state.dialogue_scroll_offset = usize::MAX;
                    state.auto_follow = true;
                }
                self.add_dialogue("System", "Game loaded successfully!".to_string());
            }
            Err(e) => {
                self.add_dialogue("System", format!("Load failed: {:#}", e));
            }
        }
    }

    /// Replace the gameplay snapshot with the global save data. Called after tools or requests
    /// change game state, so idle redraws don't need to clone the whole history.
    pub fn sync_gameplay_from_global(&mut self) {
        let snapshot = match save_data().lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        if let Route::Gameplay(state) = &mut self.route {
            let new_count = snapshot.history.len();
            let old_count = state.last_rendered_dialogue_count.unwrap_or(new_count);
            state.selected_save_data = Some(snapshot);
            if new_count > old_count && state.auto_follow {
                state.dialogue_scroll_offset = usize::MAX;
            }
            state.last_rendered_dialogue_count = Some(new_count);
        }
    }

    pub fn on_llm_chunk(&mut self, chunk: &str) {
        if let Route::Gameplay(state) = &mut self.route {
            if state.is_processing {
                state.streaming_text.push_str(chunk);
                state.tool_status = None;
                if state.auto_follow {
                    state.dialogue_scroll_offset = usize::MAX;
                }
            }
        }
    }

    pub fn on_llm_tool_call(&mut self, name: &str) {
        if let Route::Gameplay(state) = &mut self.route {
            if state.is_processing {
                state.tool_status = Some(format!("Calling tool: {}", name));
            }
        }
    }

    pub fn on_llm_tool_result(&mut self, name: &str) {
        if let Route::Gameplay(state) = &mut self.route {
            if state.is_processing {
                state.tool_status = Some(if name.is_empty() {
                    "Tool finished".to_string()
                } else {
                    format!("Tool finished: {}", name)
                });
            }
        }
        // Tools mutate the global game state and may append dialogue entries.
        self.sync_gameplay_from_global();
    }

    fn finish_processing(&mut self) -> String {
        match &mut self.route {
            Route::Gameplay(state) => {
                state.is_processing = false;
                state.processing_started_at = None;
                state.tool_status = None;
                state.cancel_generation = None;
                state.auto_follow = true;
                state.dialogue_scroll_offset = usize::MAX;
                std::mem::take(&mut state.streaming_text)
            }
            _ => String::new(),
        }
    }

    pub async fn handle_llm_response(&mut self, response: &str) {
        let streamed = self.finish_processing();
        let text = if response.trim().is_empty() { streamed } else { response.to_string() };
        let entries = parse_dialogue_segments(&text, chrono::Utc::now().timestamp_millis());
        if entries.is_empty() {
            self.add_dialogue(
                "System",
                "The model returned no narration text. Check the system prompt or try again.".to_string(),
            );
        } else {
            for entry in entries {
                self.add_dialogue(&entry.speaker, entry.content.unwrap_or_default());
            }
        }
        self.sync_gameplay_from_global();
    }

    pub fn handle_llm_error(&mut self, error: &str) {
        let partial = self.finish_processing();
        // Keep the text the player already saw, then show the failure.
        for entry in parse_dialogue_segments(&partial, chrono::Utc::now().timestamp_millis()) {
            self.add_dialogue(&entry.speaker, entry.content.unwrap_or_default());
        }
        self.add_dialogue("System", format!("LLM Error: {}", error));
        self.sync_gameplay_from_global();
    }

    pub fn handle_llm_cancelled(&mut self) {
        let partial = self.finish_processing();
        for entry in parse_dialogue_segments(&partial, chrono::Utc::now().timestamp_millis()) {
            self.add_dialogue(&entry.speaker, entry.content.unwrap_or_default());
        }
        self.add_dialogue("System", "Generation cancelled. Partial output was kept.".to_string());
        self.sync_gameplay_from_global();
    }
    
    // 进入编辑模式时重置 TextArea 状态
    fn handle_navigation_input(&mut self, event: KeyEvent) {
        if let Route::Gameplay(state) = &mut self.route {
            let (stats_len, tags_len, inventory_len) = match state.selected_save_data.as_ref() {
                Some(data) => (
                    data.stats.values().filter(|stat| matches!(stat, Stat::Numeric(_))).count(),
                    data.stats.values().filter(|stat| matches!(stat, Stat::Tag)).count(),
                    data.inventory.len(),
                ),
                None => (0, 0, 0),
            };
            let step = |selected: Option<usize>, len: usize, delta: isize| -> Option<usize> {
                if len == 0 {
                    None
                } else {
                    let current = selected.unwrap_or(0) as isize;
                    let next = (current + delta).rem_euclid(len as isize) as usize;
                    Some(next)
                }
            };

            match event.code {
                KeyCode::Enter => {
                    if state.is_processing {
                        return;
                    }
                    state.is_editing = true;
                    let mut ta = TextArea::default();
                    ta.set_cursor_line_style(Style::default());
                    state.input = ta;
                },
                KeyCode::Up => {
                    match state.selected_column {
                        ColumnType::Stats => {
                            let next = step(state.stats_state.selected(), stats_len, -1);
                            state.stats_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Tags => {
                            let next = step(state.tags_state.selected(), tags_len, -1);
                            state.tags_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Inventory => {
                            let next = step(state.inventory_state.selected(), inventory_len, -1);
                            state.inventory_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Dialogue => {
                            state.auto_follow = false;
                            if state.dialogue_scroll_offset > 0 { state.dialogue_scroll_offset -= 1; }
                        }
                    }
                },
                KeyCode::Down => {
                    match state.selected_column {
                        ColumnType::Stats => {
                            let next = step(state.stats_state.selected(), stats_len, 1);
                            state.stats_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Tags => {
                            let next = step(state.tags_state.selected(), tags_len, 1);
                            state.tags_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Inventory => {
                            let next = step(state.inventory_state.selected(), inventory_len, 1);
                            state.inventory_state.select(next);
                            state.list_scroll_offset = 0;
                        },
                        ColumnType::Dialogue => {
                            state.auto_follow = false;
                            state.dialogue_scroll_offset = state.dialogue_scroll_offset.saturating_add(1);
                        }
                    }
                },
                KeyCode::Home => {
                    match state.selected_column {
                        ColumnType::Stats => {
                            if stats_len > 0 { state.stats_state.select(Some(0)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Tags => {
                            if tags_len > 0 { state.tags_state.select(Some(0)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Inventory => {
                            if inventory_len > 0 { state.inventory_state.select(Some(0)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Dialogue => {
                            state.auto_follow = false;
                            state.dialogue_scroll_offset = 0;
                        }
                    }
                }
                KeyCode::End => {
                    match state.selected_column {
                        ColumnType::Stats => {
                            if stats_len > 0 { state.stats_state.select(Some(stats_len - 1)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Tags => {
                            if tags_len > 0 { state.tags_state.select(Some(tags_len - 1)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Inventory => {
                            if inventory_len > 0 { state.inventory_state.select(Some(inventory_len - 1)); }
                            state.list_scroll_offset = 0;
                        }
                        ColumnType::Dialogue => {
                            state.auto_follow = true;
                            state.dialogue_scroll_offset = usize::MAX;
                        }
                    }
                }
                KeyCode::Left => {
                    match state.selected_column {
                        ColumnType::Stats | ColumnType::Tags | ColumnType::Inventory => {
                            state.list_scroll_offset = state.list_scroll_offset.saturating_sub(1);
                        }
                        _ => {}
                    }
                },
                KeyCode::Right => {
                    match state.selected_column {
                        ColumnType::Stats | ColumnType::Tags | ColumnType::Inventory => {
                            state.list_scroll_offset = state.list_scroll_offset.saturating_add(1);
                        }
                        _ => {}
                    }
                },
                _ => {},
            }
        }
    }
}
