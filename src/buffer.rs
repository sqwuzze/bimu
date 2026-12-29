//! Текстовый буфер: вектор строк.
//!
//! MVP использует простой `Vec<String>` — достаточно для малых и средних
//! файлов. Для огромных файлов (логи) реализацию можно заменить на rope
//! (например, крейт `ropey`), не меняя интерфейс наружу.

/// Индекс символа внутри строки -> байтовый индекс (граница символа).
pub(crate) fn byte_index(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

/// Байтовый диапазон символа с указанным символьным индексом.
fn char_range(s: &str, char_idx: usize) -> Option<(usize, usize)> {
    let mut it = s.char_indices();
    let start = it.nth(char_idx)?.0;
    let end = it.next().map(|(b, _)| b).unwrap_or(s.len());
    Some((start, end))
}

/// Найти `query` в строке, начиная с символьной позиции `start_char`.
/// Возвращает символьный индекс начала совпадения.
fn line_find(line: &str, query: &str, start_char: usize) -> Option<usize> {
    if query.is_empty() {
        return None;
    }
    let start_byte = byte_index(line, start_char);
    let rest = line.get(start_byte..)?;
    let byte_pos = rest.find(query)?;
    Some(start_char + rest[..byte_pos].chars().count())
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    lines: Vec<String>,
}

impl Buffer {
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
        }
    }

    /// Заменить содержимое буфера текстом.
    pub fn load(&mut self, text: &str) {
        self.lines = text.split('\n').map(str::to_string).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        // Файлы с CRLF: убираем \r в конце строк
        for line in &mut self.lines {
            if line.ends_with('\r') {
                line.pop();
            }
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    #[allow(dead_code)] // будет использоваться в UI (подсказки и т.п.)
    pub fn is_empty(&self) -> bool {
        self.len() == 1 && self.lines[0].is_empty()
    }

    pub fn line(&self, row: usize) -> &str {
        &self.lines[row.min(self.lines.len() - 1)]
    }

    pub fn line_len(&self, row: usize) -> usize {
        self.line(row).chars().count()
    }

    /// Полный текст буфера (обратно совместимо с `load`).
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Вставить символ в (row, col).
    pub fn insert_char(&mut self, row: usize, col: usize, c: char) {
        let col = col.min(self.line_len(row));
        let idx = byte_index(&self.lines[row], col);
        self.lines[row].insert(idx, c);
    }

    /// Вставить строку (возможно многострочную) в (row, col), разрывая строки.
    /// Возвращает новую позицию курсора.
    pub fn insert_text(&mut self, row: usize, col: usize, text: &str) -> (usize, usize) {
        let parts: Vec<&str> = text.split('\n').collect();
        let last = parts.len() - 1;
        let col = col.min(self.line_len(row));
        let idx = byte_index(&self.lines[row], col);
        let head = self.lines[row][..idx].to_string();
        let tail = self.lines[row][idx..].to_string();

        let mut new_lines = Vec::with_capacity(parts.len());
        for (i, part) in parts.iter().enumerate() {
            let mut line = String::new();
            if i == 0 {
                line.push_str(&head);
            }
            line.push_str(part);
            if i == last {
                line.push_str(&tail);
            }
            new_lines.push(line);
        }

        self.lines.splice(row..row + 1, new_lines);

        let new_row = row + last;
        let new_col = if last == 0 {
            col + parts[0].chars().count()
        } else {
            parts[last].chars().count()
        };
        (new_row, new_col)
    }

    /// Разорвать строку в (row, col): текст от col уходит на новую строку ниже.
    pub fn split_line(&mut self, row: usize, col: usize) {
        let col = col.min(self.line_len(row));
        let idx = byte_index(&self.lines[row], col);
        let rest = self.lines[row].split_off(idx);
        self.lines.insert(row + 1, rest);
    }

    /// Backspace. Возвращает Some(новая позиция), если строки были склеены.
    pub fn backspace(&mut self, row: usize, col: usize) -> Option<(usize, usize)> {
        if col > 0 {
            if let Some((start, end)) = char_range(&self.lines[row], col - 1) {
                self.lines[row].replace_range(start..end, "");
            }
            None
        } else if row > 0 {
            let prev_len = self.line_len(row - 1);
            let cur = self.lines.remove(row);
            self.lines[row - 1].push_str(&cur);
            Some((row - 1, prev_len))
        } else {
            None
        }
    }

    /// Удалить символ под курсором (вперёд). Возвращает true, если строки склеены.
    pub fn delete_forward(&mut self, row: usize, col: usize) -> bool {
        let len = self.line_len(row);
        if col < len {
            if let Some((start, end)) = char_range(&self.lines[row], col) {
                self.lines[row].replace_range(start..end, "");
            }
            false
        } else if row + 1 < self.lines.len() {
            let next = self.lines.remove(row + 1);
            self.lines[row].push_str(&next);
            true
        } else {
            false
        }
    }

    /// Удалить всю строку целиком, вернуть её содержимое.
    pub fn remove_line(&mut self, row: usize) -> String {
        let line = self.lines.remove(row);
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        line
    }

    /// Удалить слово перед курсором. Возвращает число удалённых символов.
    pub fn cut_word(&mut self, row: usize, col: usize) -> usize {
        let chars: Vec<char> = self.lines[row].chars().collect();
        let end = col.min(chars.len());
        if end == 0 {
            return 0;
        }
        // Пропускаем пробелы между словом и курсором
        let mut start = end;
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        // Границы слова
        let mut word_start = start;
        while word_start > 0 && !chars[word_start - 1].is_whitespace() {
            word_start -= 1;
        }
        if word_start == start || word_start == end {
            return 0;
        }
        let b0 = byte_index(&self.lines[row], word_start);
        let b1 = byte_index(&self.lines[row], end);
        self.lines[row].replace_range(b0..b1, "");
        end - word_start
    }

    /// Будет ли `cut_word` что-то удалять в (row, col): есть ли слово
    /// (не пробелы) перед курсором. Используется, чтобы не засорять
    /// историю отмены пустыми действиями.
    pub fn can_cut_word(&self, row: usize, col: usize) -> bool {
        let chars: Vec<char> = self.lines[row].chars().collect();
        let end = col.min(chars.len());
        if end == 0 {
            return false;
        }
        // Пропускаем пробелы перед словом (как в cut_word)
        let mut start = end;
        while start > 0 && chars[start - 1].is_whitespace() {
            start -= 1;
        }
        start > 0 && !chars[start - 1].is_whitespace()
    }

    /// Удалить диапазон [(r1,c1), (r2,c2)) — от начала до конца, не включая
    /// конец. Колонки — символьные индексы. Возвращает удалённый текст
    /// (строки через \n). Используется при замене выделения вводом.
    pub fn delete_range(&mut self, r1: usize, c1: usize, r2: usize, c2: usize) -> String {
        let mut text = String::new();
        if r1 == r2 {
            // Одна строка: вырезаём кусок внутри неё
            let b0 = byte_index(&self.lines[r1], c1);
            let b1 = byte_index(&self.lines[r1], c2);
            text.push_str(&self.lines[r1][b0..b1]);
            self.lines[r1].replace_range(b0..b1, "");
            return text;
        }
        // Многострочное: head — хвост r1, tail — начало r2 (уходят в текст),
        // before/after — края, которые остаются и склеиваются в строке r1
        let b1 = byte_index(&self.lines[r1], c1);
        let b2 = byte_index(&self.lines[r2], c2);
        let before = self.lines[r1][..b1].to_string();
        let after = self.lines[r2][b2..].to_string();
        let head = self.lines[r1][b1..].to_string();
        let tail = self.lines[r2][..b2].to_string();

        text.push_str(&head);
        for r in (r1 + 1)..r2 {
            text.push('\n');
            text.push_str(&self.lines[r]);
        }
        text.push('\n');
        text.push_str(&tail);

        self.lines[r1] = before + &after;
        self.lines.drain((r1 + 1)..=r2);
        text
    }

    /// Поиск `query`, начиная с (from_row, from_col) с переходом на начало файла.
    pub fn find(&self, query: &str, from_row: usize, from_col: usize) -> Option<(usize, usize)> {
        if query.is_empty() {
            return None;
        }
        let n = self.lines.len();
        let from_row = from_row.min(n - 1);
        // Проход 1: от курсора до конца файла
        for row in from_row..n {
            let start = if row == from_row {
                from_col.min(self.line_len(row))
            } else {
                0
            };
            if let Some(pos) = line_find(&self.lines[row], query, start) {
                return Some((row, pos));
            }
        }
        // Проход 2 (заворот): начало файла до позиции курсора
        for row in 0..from_row {
            if let Some(pos) = line_find(&self.lines[row], query, 0) {
                return Some((row, pos));
            }
        }
        line_find(&self.lines[from_row], query, 0).map(|pos| (from_row, pos))
    }
}

#[cfg(test)]
mod tests {
    use super::Buffer;

    #[test]
    fn can_cut_word_detects_word_before_cursor() {
        let mut b = Buffer::new();
        b.load("hello world");
        assert!(b.can_cut_word(0, 5), "перед курсором слово hello");
        assert!(b.can_cut_word(0, 11), "перед курсором слово world");
        assert!(!b.can_cut_word(0, 0), "начало строки — удалять нечего");
        b.load("   ");
        assert!(!b.can_cut_word(0, 3), "перед курсором только пробелы");
    }

    #[test]
    fn can_cut_word_matches_cut_word() {
        // can_cut_word не должен врать: если true — cut_word удалит символы
        for line in ["abc", "  def", "x y", ""] {
            let mut buf = Buffer::new();
            buf.load(line);
            for col in 0..=buf.line_len(0) {
                if buf.can_cut_word(0, col) {
                    let n = buf.cut_word(0, col);
                    assert!(n > 0, "can_cut_word=true, но cut_word вернул 0: {line:?} col={col}");
                }
            }
        }
    }

    #[test]
    fn delete_range_single_line() {
        let mut b = Buffer::new();
        b.load("abcde");
        assert_eq!(b.delete_range(0, 1, 0, 3), "bc");
        assert_eq!(b.text(), "ade");
    }

    #[test]
    fn delete_range_multi_line() {
        let mut b = Buffer::new();
        b.load("aaa\nbbb\nccc\nddd");
        // Выделение «aa \n bbb \n cc»: остаются края «a» и «c\nddd»
        assert_eq!(b.delete_range(0, 1, 2, 2), "aa\nbbb\ncc");
        assert_eq!(b.text(), "ac\nddd");
    }

    #[test]
    fn delete_range_whole_lines() {
        let mut b = Buffer::new();
        b.load("aaa\nbbb\nccc");
        // Выделение до конца строки r2 не включает её содержимое:
        // вырезаны строка 0 и её перевод строки
        assert_eq!(b.delete_range(0, 0, 1, 0), "aaa\n");
        assert_eq!(b.text(), "bbb\nccc");
    }

    #[test]
    fn delete_range_multibyte() {
        let mut b = Buffer::new();
        b.load("привет мир");
        // Символы 3..7 = «вет » (в,е,т,пробел); остаются «при» + «мир»
        assert_eq!(b.delete_range(0, 3, 0, 7), "вет ");
        assert_eq!(b.text(), "примир");
    }
}