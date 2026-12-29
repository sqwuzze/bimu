//! Отмена/повтор (undo/redo).
//!
//! История хранит снимки буфера (текст + позиция курсора + флаг dirty).
//! Снимки ограничены бюджетом памяти: на больших файлах сохраняется меньше
//! шагов отмены, чтобы история не «съедала» ОЗУ.

/// Снимок текста буфера, позиции курсора и флага несохранённых изменений.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub text: String,
    pub row: usize,
    pub col: usize,
    pub dirty: bool,
}

impl Snapshot {
    /// Приблизительный размер снимка в байтах (для бюджетной оценки).
    fn size(&self) -> usize {
        self.text.len() + 64
    }
}

/// Стек отмены/повтора с бюджетом памяти.
#[derive(Debug)]
pub struct UndoHistory {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Суммарный размер снимков в стеке отмены
    undo_bytes: usize,
    /// Суммарный размер снимков в стеке повтора
    redo_bytes: usize,
    /// Бюджет памяти на каждый стек
    budget: usize,
    /// Максимум снимков (даже если бюджет позволяет)
    cap: usize,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            redo_bytes: 0,
            budget: 64 * 1024 * 1024, // 64 МиБ на стек
            cap: 200,
        }
    }
}

impl UndoHistory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Зафиксировать состояние до изменения и очистить ветку повтора.
    pub fn checkpoint(&mut self, snap: Snapshot) {
        self.redo.clear();
        self.redo_bytes = 0;
        Self::push_capped(&mut self.undo, &mut self.undo_bytes, snap, self.budget, self.cap);
    }

    /// Положить снимок в стек отмены (используется при redo).
    pub fn push_undo(&mut self, snap: Snapshot) {
        Self::push_capped(&mut self.undo, &mut self.undo_bytes, snap, self.budget, self.cap);
    }

    /// Положить снимок в стек повтора (используется при undo).
    pub fn push_redo(&mut self, snap: Snapshot) {
        Self::push_capped(&mut self.redo, &mut self.redo_bytes, snap, self.budget, self.cap);
    }

    /// Достать последний снимок отмены.
    pub fn pop_undo(&mut self) -> Option<Snapshot> {
        let snap = self.undo.pop();
        if let Some(s) = &snap {
            self.undo_bytes = self.undo_bytes.saturating_sub(s.size());
        }
        snap
    }

    /// Достать последний снимок повтора.
    pub fn pop_redo(&mut self) -> Option<Snapshot> {
        let snap = self.redo.pop();
        if let Some(s) = &snap {
            self.redo_bytes = self.redo_bytes.saturating_sub(s.size());
        }
        snap
    }

    /// Очистить историю (открыли или создали новый файл).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
        self.redo_bytes = 0;
    }

    /// Положить снимок в стек, вытесняя старые при превышении бюджета/лимита.
    fn push_capped(stack: &mut Vec<Snapshot>, bytes: &mut usize, snap: Snapshot, budget: usize, cap: usize) {
        let size = snap.size();
        stack.push(snap);
        *bytes += size;
        // Всегда оставляем хотя бы один снимок, даже если он больше бюджета
        while stack.len() > 1 && (stack.len() > cap || *bytes > budget) {
            let old = stack.remove(0);
            *bytes = bytes.saturating_sub(old.size());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &str) -> Snapshot {
        Snapshot { text: text.into(), row: 0, col: 0, dirty: true }
    }

    #[test]
    fn checkpoint_clears_redo() {
        let mut h = UndoHistory::new();
        h.checkpoint(snap("a"));
        h.checkpoint(snap("b"));
        h.push_redo(snap("r"));
        assert!(h.pop_redo().is_some());
        h.checkpoint(snap("c"));
        assert!(h.pop_redo().is_none(), "checkpoint должен очищать ветку повтора");
        assert_eq!(h.pop_undo().unwrap().text, "c");
        assert_eq!(h.pop_undo().unwrap().text, "b");
    }

    #[test]
    fn cap_limits_history() {
        let mut h = UndoHistory { cap: 3, ..UndoHistory::new() };
        for i in 0..10 {
            h.checkpoint(snap(&i.to_string()));
        }
        assert_eq!(h.pop_undo().unwrap().text, "9");
        assert_eq!(h.pop_undo().unwrap().text, "8");
        assert_eq!(h.pop_undo().unwrap().text, "7");
        assert!(h.pop_undo().is_none());
    }

    #[test]
    fn budget_keeps_single_snapshot_when_over() {
        let mut h = UndoHistory { budget: 100, ..UndoHistory::new() };
        // Каждый снимок больше бюджета — остаётся только последний
        h.checkpoint(snap(&"x".repeat(200)));
        h.checkpoint(snap(&"y".repeat(200)));
        assert_eq!(h.pop_undo().unwrap().text, "y".repeat(200));
        assert!(h.pop_undo().is_none());
    }

    #[test]
    fn clear_empties_both_stacks() {
        let mut h = UndoHistory::new();
        h.checkpoint(snap("a"));
        h.push_redo(snap("b"));
        h.clear();
        assert!(h.pop_undo().is_none());
        assert!(h.pop_redo().is_none());
    }

    #[test]
    fn undo_redo_roundtrip() {
        // Типичный сценарий: два изменения, отмена обоих, повтор обоих
        let mut h = UndoHistory::new();
        h.checkpoint(snap(""));
        h.checkpoint(snap("a"));
        // undo -> "a", в redo уходит ""
        let s = h.pop_undo().unwrap();
        h.push_redo(snap("ab"));
        assert_eq!(s.text, "a");
        let s = h.pop_undo().unwrap();
        h.push_redo(snap("a"));
        assert_eq!(s.text, "");
        // redo в обратном порядке
        assert_eq!(h.pop_redo().unwrap().text, "a");
        assert_eq!(h.pop_redo().unwrap().text, "ab");
        assert!(h.pop_redo().is_none());
    }
}