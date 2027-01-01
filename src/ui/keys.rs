//! Keyboard handling.

use super::*;

/// Shortcuts that act on the Clean up list, which isn't on screen in Settings.
pub(super) fn list_only(key: &str, cmd: bool) -> bool {
    key == "backspace" || (cmd && matches!(key, "a" | "k" | "r"))
}

impl TidyDeps {
    pub(super) fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let cmd = k.modifiers.platform || k.modifiers.control;
        if cmd && let Some(page) = match k.key.as_str() {
            "1" => Some(Page::Results),
            "2" => Some(Page::Storage),
            "3" => Some(Page::Ports),
            // Again goes back to the list, like Esc.
            "," if self.page == Page::Settings => Some(Page::Results),
            "," => Some(Page::Settings),
            _ => None,
        } {
            self.go(page);
            cx.notify();
            return;
        }
        if matches!(self.page, Page::Storage | Page::Ports) {
            if self.tool_key(k, cmd, window, cx) {
                cx.notify();
            }
            return;
        }
        if self.page == Page::Settings && !self.suggest_open {
            if list_only(&k.key, cmd) {
                return;
            }
        }
        if self.suggest_open {
            match k.key.as_str() {
                "escape" if !self.query.is_empty() => {
                    self.query.clear();
                    self.sug_cursor = None;
                }
                "escape" => self.close_panel(),
                "up" => self.move_sug(-1),
                "down" => self.move_sug(1),
                "enter" => match self.sug_cursor {
                    Some(c) => self.pick_suggestion(c, cmd),
                    None if self.editing.is_some() => self.editing = None,
                    None => self.close_panel(),
                },
                "backspace" => {
                    if self.query.pop().is_none() {
                        match self.editing.take() {
                            Some(i) if i < self.filters.len() => {
                                self.filters.remove(i);
                                self.suggest_open = false;
                            }
                            _ => {
                                self.filters.pop();
                            }
                        }
                    }
                    self.sug_cursor = if self.query.is_empty() { None } else { Some(0) };
                }
                "left" if self.query.is_empty() && !self.filters.is_empty() => {
                    let i = self.editing.map_or(self.filters.len() - 1, |i| i.saturating_sub(1));
                    self.edit_chip(i);
                }
                "right" if self.query.is_empty() && self.editing.is_some() => {
                    let i = self.editing.unwrap() + 1;
                    if i < self.filters.len() {
                        self.edit_chip(i);
                    } else {
                        self.editing = None;
                    }
                }
                _ if !cmd => match &k.key_char {
                    Some(ch) if !ch.chars().any(char::is_control) => {
                        self.query.push_str(ch);
                        self.sug_cursor = Some(0);
                        self.sug_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    _ => return,
                },
                _ => return,
            }
            cx.notify();
            return;
        }
        match k.key.as_str() {
            "escape" => {
                if self.page == Page::Settings {
                    self.page = Page::Results;
                } else {
                    self.filters.clear();
                }
            }
            "f" if cmd => {
                self.page = Page::Results;
                self.suggest_open = true;
            }
            "up" if self.page == Page::Results => self.move_cursor(-1),
            "down" if self.page == Page::Results => self.move_cursor(1),
            "backspace" if cmd => self.request_clear(window, cx),
            "backspace" => {
                self.filters.pop();
            }
            "space" | "enter" if !cmd && self.page == Page::Results => {
                if let Some(r) = self.cursor.and_then(|c| self.rows.get_mut(c)) {
                    r.selected = !r.selected;
                }
            }
            "a" if cmd => {
                for i in self.shown_items() {
                    let kept = auto::is_kept(&self.rows[i].item.path, &self.auto.keep);
                    self.rows[i].selected = !kept;
                }
            }
            "r" if cmd => {
                if let Some(r) = self.cursor.and_then(|c| self.rows.get(c)).filter(|r| r.item.path.exists()) {
                    cx.reveal_path(&r.item.path);
                }
            }
            "k" if cmd => {
                if let Some(c) = self.cursor {
                    self.toggle_keep(c, cx);
                }
            }
            _ if !cmd => match &k.key_char {
                Some(ch) if !ch.chars().any(char::is_control) => {
                    self.page = Page::Results;
                    self.suggest_open = true;
                    self.sug_cursor = Some(0);
                    self.query.push_str(ch);
                }
                _ => return,
            },
            _ => return,
        }
        cx.notify();
    }

    /// Keys on the Storage and Ports pages: typing searches the page itself.
    pub(super) fn tool_key(&mut self, k: &gpui::Keystroke, cmd: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let searchable = self.page == Page::Ports || self.storage_ready();
        match k.key.as_str() {
            "backspace" if !cmd && !self.tool_query.is_empty() => {
                self.tool_query.pop();
                self.tool_query_changed();
                return true;
            }
            "escape" if !self.tool_query.is_empty() => {
                self.tool_query.clear();
                self.tool_query_changed();
                return true;
            }
            _ => {}
        }
        let used = if self.page == Page::Ports { self.ports_key(&k.key, cmd, window, cx) } else { self.storage_key(&k.key, cmd, cx) };
        if used {
            return true;
        }
        if k.key == "escape" {
            self.go(Page::Results);
            return true;
        }
        match &k.key_char {
            Some(ch) if !cmd && searchable && !ch.chars().any(char::is_control) => {
                self.tool_query.push_str(ch);
                self.tool_query_changed();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_leaves_the_hidden_list_alone() {
        for key in ["backspace", "a", "k", "r"] {
            assert!(list_only(key, true), "{key}");
        }
        assert!(list_only("backspace", false), "it would drop a filter you can't see");
        assert!(!list_only("f", true) && !list_only("escape", false) && !list_only("a", false));
    }
}
