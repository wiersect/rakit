/// Half-open byte range within the UTF-8 source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// The location and explanation of a compilation error.
#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: Span,
    pub message: String,
}

impl Diagnostic {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }

    /// Render the first offending line, with one-based line and column numbers.
    pub fn render(&self, filename: &str, source: &str) -> String {
        let Some(prefix) = source.get(..self.span.start) else {
            return format!("{filename}: error: {}", self.message);
        };
        let number = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
        let start = prefix.rfind('\n').map_or(0, |pos| pos + 1);
        let line = source[start..]
            .split('\n')
            .next()
            .unwrap_or("")
            .trim_end_matches('\r');
        let indent = &source[start..self.span.start];
        let column = indent.chars().count() + 1;
        let width = number.to_string().len();
        let padding = indent
            .chars()
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect::<String>();
        let mark = source
            .get(self.span.start..self.span.end.min(start + line.len()))
            .unwrap_or("")
            .chars()
            .count()
            .max(1);
        format!(
            "{filename}:{number}:{column}: error: {}\n{number} | {line}\n{space:width$} | {padding}{}",
            self.message, "^".repeat(mark), space = ""
        )
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Diagnostic {}
