#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub symbol: String,
    pub enabled: bool,
    pub muted: bool,
}

impl Row {
    pub fn new(id: &str, title: &str, detail: &str, symbol: &str) -> Self {
        Row {
            id: id.to_owned(),
            title: title.to_owned(),
            detail: detail.to_owned(),
            symbol: symbol.to_owned(),
            enabled: true,
            muted: false,
        }
    }
}

pub const PASSWORDS_APP: &str = "/System/Applications/Passwords.app";
pub const PASSWORDS_ICON: &str = "app:passwords";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Menu,
    Glass,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub row: f64,
    pub notice: f64,
    pub between: f64,
    pub inset: f64,
    pub gap: f64,
    pub min_width: f64,
    pub max_width: f64,
}

pub const MAX_ROWS: usize = 6;

const MENU: Metrics = Metrics {
    row: 36.0,
    notice: 62.0,
    between: 0.0,
    inset: 5.0,
    gap: 2.0,
    min_width: 240.0,
    max_width: 420.0,
};

const GLASS: Metrics = Metrics {
    row: 44.0,
    notice: 76.0,
    between: 2.0,
    inset: 6.0,
    gap: 8.0,
    min_width: 276.0,
    max_width: 276.0,
};

impl Look {
    pub const fn metrics(self) -> Metrics {
        match self {
            Look::Menu => MENU,
            Look::Glass => GLASS,
        }
    }

    pub fn row_height(self, row: &Row) -> f64 {
        if row.enabled {
            self.metrics().row
        } else {
            self.metrics().notice
        }
    }

    pub fn content_height(self, rows: &[Row]) -> f64 {
        let gaps = rows.len().saturating_sub(1) as f64 * self.metrics().between;
        rows.iter().map(|row| self.row_height(row)).sum::<f64>() + gaps
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn under(field: Frame, screen: Frame, width: f64, height: f64, gap: f64) -> Frame {
    let mut y = field.y - gap - height;
    if y < screen.y && field.y + field.height + gap + height <= screen.y + screen.height {
        y = field.y + field.height + gap;
    }
    let x = field.x.min(screen.x + screen.width - width).max(screen.x);
    Frame {
        x,
        y,
        width,
        height,
    }
}

pub fn panel_frame(look: Look, rows: &[Row], field: Frame, screen: Frame) -> Frame {
    let metrics = look.metrics();
    let width = metrics.max_width.min(metrics.min_width.max(field.width));
    let height = look.content_height(&rows[..rows.len().min(MAX_ROWS)]) + metrics.inset * 2.0;
    under(field, screen, width, height, metrics.gap)
}

pub fn next_selection(rows: &[Row], selected: Option<usize>, step: i32) -> Option<usize> {
    let choices: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].enabled).collect();
    if choices.is_empty() {
        return None;
    }
    let count = choices.len() as i32;
    let position = selected.and_then(|s| choices.iter().position(|c| *c == s));
    let next = match position {
        Some(at) => ((at as i32 + step) % count + count) % count,
        None if step > 0 => 0,
        None => count - 1,
    };
    Some(choices[next as usize])
}

pub const CODE_DIGITS: usize = 6;
pub const CODE_SIZE: (f64, f64) = (276.0, 116.0);

#[derive(Default)]
pub struct CodeEntry {
    digits: String,
}

impl CodeEntry {
    pub fn insert(&mut self, text: &str) -> bool {
        let room = CODE_DIGITS - self.digits.len();
        let typed = text.chars().filter(char::is_ascii_digit).take(room);
        self.digits.extend(typed);
        self.digits.len() == CODE_DIGITS
    }

    pub fn erase(&mut self) {
        self.digits.pop();
    }

    pub fn digits(&self) -> &str {
        &self.digits
    }
}

pub fn code_frame(field: Frame, screen: Frame) -> Frame {
    let (width, height) = CODE_SIZE;
    under(field, screen, width, height, GLASS.gap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(n: usize) -> Vec<Row> {
        (0..n)
            .map(|i| Row::new(&i.to_string(), "t", "", "key.fill"))
            .collect()
    }

    #[test]
    fn panels_sit_under_the_field_and_flip_when_the_screen_ends() {
        let screen = Frame {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 800.0,
        };
        let field = Frame {
            x: 100.0,
            y: 400.0,
            width: 100.0,
            height: 20.0,
        };
        let below = panel_frame(Look::Menu, &rows(2), field, screen);
        assert_eq!(below.width, MENU.min_width);
        assert_eq!(below.height, 2.0 * MENU.row + 2.0 * MENU.inset);
        assert_eq!(below.y, 400.0 - MENU.gap - below.height);
        let low = Frame { y: 30.0, ..field };
        let above = panel_frame(Look::Menu, &rows(8), low, screen);
        assert_eq!(above.height, 6.0 * MENU.row + 2.0 * MENU.inset);
        assert_eq!(above.y, 30.0 + 20.0 + MENU.gap);
        let right = Frame { x: 900.0, ..field };
        assert_eq!(
            panel_frame(Look::Menu, &rows(1), right, screen).x,
            1000.0 - MENU.min_width
        );
    }

    #[test]
    fn three_logins_under_a_field_match_the_system_list() {
        let screen = Frame {
            x: 0.0,
            y: 0.0,
            width: 1000.0,
            height: 800.0,
        };
        let field = Frame {
            x: 100.0,
            y: 400.0,
            width: 352.0,
            height: 40.0,
        };
        let shown = panel_frame(Look::Glass, &rows(3), field, screen);
        assert_eq!((shown.width, shown.height), (276.0, 148.0));
        assert_eq!((shown.x, shown.y), (100.0, 400.0 - 8.0 - 148.0));
    }

    #[test]
    fn a_code_takes_six_digits_typed_or_pasted_and_nothing_else() {
        let mut entry = CodeEntry::default();
        assert!(!entry.insert("1"));
        assert!(!entry.insert("a \u{0661}"));
        assert_eq!(entry.digits(), "1");
        entry.erase();
        entry.erase();
        assert_eq!(entry.digits(), "");
        assert!(entry.insert("123 4567"));
        assert_eq!(entry.digits(), "123456");
        assert!(entry.insert("8"));
        assert_eq!(entry.digits(), "123456");
    }

    #[test]
    fn selection_wraps_over_enabled_rows() {
        let mut list = rows(3);
        list[1].enabled = false;
        assert_eq!(next_selection(&list, None, 1), Some(0));
        assert_eq!(next_selection(&list, None, -1), Some(2));
        assert_eq!(next_selection(&list, Some(0), 1), Some(2));
        assert_eq!(next_selection(&list, Some(2), 1), Some(0));
        assert_eq!(next_selection(&[], None, 1), None);
    }
}
