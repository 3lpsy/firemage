/// Token kinds shared by every syntax; each maps to one `.tok-*` class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Plain,
    Comment,
    String,
    Number,
    Key,
    Section,
    Keyword,
    Variable,
    Operator,
}
impl Class {
    pub fn css(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Comment => "tok-comment",
            Self::String => "tok-string",
            Self::Number => "tok-number",
            Self::Key => "tok-key",
            Self::Section => "tok-section",
            Self::Keyword => "tok-keyword",
            Self::Variable => "tok-variable",
            Self::Operator => "tok-operator",
        }
    }
}

/// One source line without its newline; the spans cover every byte in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    spans: Vec<(usize, Class)>,
}
impl Line {
    pub(crate) fn new(text: &str, spans: Spans) -> Self {
        Self {
            text: text.into(),
            spans: spans.finish(text.len()),
        }
    }
    /// The line's text in classified pieces.
    pub fn tokens(&self) -> impl Iterator<Item = (&str, Class)> {
        let mut start = 0;
        self.spans.iter().map(move |&(end, class)| {
            let text = &self.text[start..end];
            start = end;
            (text, class)
        })
    }
}

/// Span ends collected by a tokenizer; adjacent spans of one class merge.
#[derive(Default)]
pub(crate) struct Spans(Vec<(usize, Class)>);
impl Spans {
    pub fn end(&self) -> usize {
        self.0.last().map_or(0, |span| span.0)
    }
    pub fn push(&mut self, end: usize, class: Class) {
        if end <= self.end() {
            return;
        }
        match self.0.last_mut() {
            Some(last) if last.1 == class => last.0 = end,
            _ => self.0.push((end, class)),
        }
    }
    fn finish(mut self, len: usize) -> Vec<(usize, Class)> {
        self.push(len, Class::Plain);
        self.0
    }
}
