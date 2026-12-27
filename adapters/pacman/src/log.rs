//! pacman's own log, whose lines look like `[2026-12-22T14:07:00+0100] [ALPM] installed jq (1-1)`.

/// One line. What a script prints is in the log too, with another source, and can say anything.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line<'l> {
    pub time: &'l str,
    source: &'l str,
    text: &'l str,
}

pub(crate) fn lines(log: &str) -> impl Iterator<Item = Line<'_>> {
    log.lines().filter_map(|line| {
        let (time, rest) = line.strip_prefix('[')?.split_once("] [")?;
        let (source, text) = rest.split_once("] ")?;
        Some(Line { time, source, text })
    })
}

impl<'l> Line<'l> {
    /// What the library that every front end uses has done.
    pub fn event(&self) -> Option<&'l str> {
        (self.source == "ALPM").then_some(self.text)
    }

    /// Whether pacman was started here.
    pub fn is_start(&self) -> bool {
        self.source == "PACMAN" && self.text.starts_with("Running '")
    }

    /// Whether pacman was started here by the operation with this mark.
    pub fn is_start_of(&self, mark: &str) -> bool {
        self.is_start() && self.text.contains(mark)
    }
}
