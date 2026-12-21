//! Preserve shared Excel expressions beyond Work's numeric preview as text.
//! Only A1 coordinates move. Worksheet qualifiers, function names, quoted
//! strings and scientific notation are copied verbatim without evaluation.
use super::{address, Cell, SharedFormula, TabNames};

const MAX_BYTES: usize = 4096;
const MAX_REFERENCES: usize = 128;

struct Reference {
    start: usize,
    end: usize,
    token: SharedFormula,
}

pub(super) struct Template {
    source: String,
    references: Vec<Reference>,
    pub(super) qualified: bool,
}

impl Template {
    pub(super) fn read(
        source: &str, anchor: Cell, reference_count: &mut usize, tabs: &TabNames,
    ) -> Option<Self> {
        if source.len() > MAX_BYTES { return None; }
        let mut parser = Parser {
            source, anchor, tabs, offset: 0, references: Vec::new(), qualified: false,
        };
        parser.expression(0)?;
        if parser.offset != source.len() { return None; }
        // Each coordinate retains its own small parsed template. Bound that
        // storage independently of the worksheet's shared master byte limit.
        let count = reference_count.checked_add(parser.references.len())?;
        if count > 32_768 { return None; }
        *reference_count = count;
        Some(Self {
            source: source.to_owned(), references: parser.references, qualified: parser.qualified,
        })
    }

    pub(super) fn shifted(&self, target: Cell) -> Option<String> {
        let mut result = String::with_capacity(self.source.len());
        let mut start = 0;
        for part in &self.references {
            result.push_str(self.source.get(start..part.start)?);
            result.push_str(&part.token.shifted(target)?);
            start = part.end;
        }
        result.push_str(self.source.get(start..)?);
        (result.len() <= MAX_BYTES).then_some(result)
    }
}

struct Parser<'a> {
    source: &'a str,
    anchor: Cell,
    tabs: &'a TabNames,
    qualified: bool,
    offset: usize,
    references: Vec<Reference>,
}

#[cfg(test)]
#[test]
fn shared_formula_preserves_optional_arguments_and_error_literals() {
    let tabs = TabNames::default();
    let anchor = Cell { row: 1, column: 1 };
    let target = Cell { row: 2, column: 2 };
    let read = |s: &str| Template::read(s, anchor, &mut 0, &tabs);
    let text = read("IFERROR(INDEX($A2:B$4, ,A2),#N/A)").unwrap();
    assert_eq!(text.shifted(target).as_deref(), Some("IFERROR(INDEX($A3:C$4, ,B3),#N/A)"));
    let text = read("TRUNC($A2,-1)+TRUNC(A$2)").unwrap();
    assert_eq!(text.shifted(target).as_deref(), Some("TRUNC($A3,-1)+TRUNC(B$2)"));
    let text = read("IF(A2=1,#DIV/0!,)").unwrap();
    assert_eq!(text.shifted(target).as_deref(), Some("IF(B3=1,#DIV/0!,)"));
    for invalid in ["IF(#REF!A2,,)", "IF(A2,#unknown,)", "IF(A2,[file]Other!A2,)", "CUSTOM(,A2)"] {
        assert!(read(invalid).is_none());
    }
}

#[cfg(test)]
#[test]
fn shared_statistical_formulas_translate_without_evaluation() {
    let tabs = TabNames::default();
    let anchor = Cell { row: 1, column: 1 };
    let target = Cell { row: 2, column: 2 };
    for name in ["VAR", "VARP", "VAR.S", "VAR.P", "STDEV", "STDEVP", "STDEV.S", "STDEV.P"] {
        let source = format!("{name}($A2:B$4)");
        let template = Template::read(&source, anchor, &mut 0, &tabs).unwrap();
        assert_eq!(template.shifted(target), Some(format!("{name}($A3:C$4)")));
    }
    let source = "_xlfn.STDEV.S(A2:A4)";
    let template = Template::read(source, anchor, &mut 0, &tabs).unwrap();
    assert_eq!(template.shifted(target).as_deref(), Some("_xlfn.STDEV.S(B3:B5)"));
    for source in ["VAR.S([file]Sheet1!A2)", "STDEV.S(CUSTOM(A2))", "VAR.S(A2,NamedRange)"] {
        assert!(Template::read(source, anchor, &mut 0, &tabs).is_none());
    }
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.source.as_bytes().get(self.offset).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() != Some(byte) { return false; }
        self.offset += 1;
        true
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.offset += 1;
        }
    }

    fn digits(&mut self) -> bool {
        let start = self.offset;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) { self.offset += 1; }
        self.offset != start
    }

    fn number(&mut self) -> Option<()> {
        let integer = self.digits();
        let fraction = self.take(b'.') && self.digits();
        if !(integer || fraction) { return None; }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') { self.take(b'-'); }
            if !self.digits() { return None; }
        }
        Some(())
    }

    fn string(&mut self) -> Option<()> {
        self.offset += 1;
        // The only bytes recognized inside a string are the closing quote
        // and Excel's doubled quote. UTF-8 content remains byte-for-byte intact.
        loop {
            let quote = self.source.get(self.offset..)?.find('"')?;
            self.offset += quote + 1;
            if !self.take(b'"') { return Some(()); }
        }
    }

    fn word(&mut self) -> Option<&'a str> {
        let start = self.offset;
        while self.peek().is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'$' | b'_' | b'.')) {
            self.offset += 1;
        }
        if self.offset == start { return None; }
        self.source.get(start..self.offset)
    }

    fn reference(&mut self, start: usize, raw: &str) -> Option<()> {
        if self.references.len() >= MAX_REFERENCES { return None; }
        address(raw)?;
        // Use the same mixed-anchor rules and worksheet limits as the local
        // evaluator. Never feed an arbitrary Excel expression to it.
        self.references.push(Reference {
            start, end: start + raw.len(), token: SharedFormula::read(raw, self.anchor)?,
        });
        Some(())
    }

    /// Match an entire worksheet qualifier before looking for an A1 token.
    /// In particular, the "Q1" in 'Q1 Data'!A2 is never a shifted coordinate.
    /// Decode doubled apostrophes only for matching the workbook's tab index.
    fn qualifier(&mut self) -> Option<String> {
        let tail = self.source.get(self.offset..)?;
        let (key, length) = if tail.starts_with('\'') {
            let mut next = 1;
            loop {
                let end = next + tail.get(next..)?.find('\'')?;
                match tail.as_bytes().get(end + 1).copied() {
                    Some(b'\'') => next = end + 2,
                    Some(b'!') => {
                        let name = tail.get(1..end)?.replace("''", "'");
                        break (self.tabs.visible_key(&name)?, end + 2);
                    }
                    _ => return None,
                }
            }
        } else {
            if !tail.starts_with(|c: char| c.is_alphabetic() || c == '_') { return None; }
            let end = tail.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.')?;
            if tail.as_bytes().get(end) != Some(&b'!') { return None; }
            (self.tabs.visible_key(tail.get(..end)?)?, end + 1)
        };
        self.offset += length;
        self.qualified = true;
        Some(key)
    }

    fn reference_or_range(&mut self, start: usize, raw: &str, sheet: Option<&str>) -> Option<()> {
        self.reference(start, raw)?;
        self.space();
        if self.take(b':') {
            self.space();
            // A range can inherit its first sheet or repeat the same sheet.
            // Never guess a three-dimensional or mixed-sheet rectangle.
            if let Some(end_sheet) = self.qualifier() {
                if sheet != Some(end_sheet.as_str()) { return None; }
            }
            let start = self.offset;
            let end = self.word()?;
            self.reference(start, end)?;
        }
        Some(())
    }

    fn term(&mut self, depth: usize) -> Option<()> {
        if let Some(sheet) = self.qualifier() {
            let start = self.offset;
            let raw = self.word()?;
            return self.reference_or_range(start, raw, Some(&sheet));
        }
        match self.peek()? {
            b'"' => return self.string(),
            b'#' => {
                // An explicit error value can appear inside IF or IFERROR.
                // Never treat a broken reference followed by an address
                // as a token we can safely translate.
                let rest = self.source.get(self.offset..)?;
                let error = ["#N/A", "#NULL!", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!"]
                    .into_iter().find(|literal| {
                        rest.get(..literal.len()).is_some_and(|s| s.eq_ignore_ascii_case(literal))
                    })?;
                self.offset += error.len();
                return Some(());
            }
            b'0'..=b'9' | b'.' => return self.number(),
            b'(' => {
                self.offset += 1;
                self.expression(depth + 1)?;
                return self.take(b')').then_some(());
            }
            _ => {}
        }
        let start = self.offset;
        let raw = self.word()?;
        self.space();
        if self.take(b'(') {
            let upper = raw.to_ascii_uppercase();
            let name = upper.strip_prefix("_XLFN.").unwrap_or(&upper);
            // Reject names, custom functions and external references. Recognize
            // a function only in call position, including names such as LOG10.
            if !matches!(name,
                "IF" | "IFS" | "IFERROR" | "IFNA" | "AND" | "OR" | "NOT" | "TRUE" | "FALSE"
                | "SUM" | "AVERAGE" | "COUNT" | "PRODUCT" | "MIN" | "MAX" | "COUNTA" | "COUNTBLANK"
                | "VAR" | "VARP" | "VAR.S" | "VAR.P" | "STDEV" | "STDEVP" | "STDEV.S" | "STDEV.P"
                | "SUMIF" | "SUMIFS" | "COUNTIF" | "COUNTIFS" | "AVERAGEIF" | "AVERAGEIFS"
                | "ROUND" | "ROUNDUP" | "ROUNDDOWN" | "TRUNC" | "ABS" | "INT" | "SIGN" | "MOD" | "SQRT" | "LOG10"
                | "VLOOKUP" | "HLOOKUP" | "XLOOKUP" | "INDEX" | "MATCH" | "ISBLANK" | "ISNUMBER"
                | "TEXT" | "LEN" | "TRIM" | "LEFT" | "RIGHT" | "MID" | "UPPER" | "LOWER"
                | "CONCAT" | "CONCATENATE" | "TEXTJOIN" | "DATE" | "YEAR" | "MONTH" | "DAY" | "TODAY"
            ) { return None; }
            self.space();
            if self.take(b')') { return Some(()); }
            // Excel preserves omitted positional arguments as empty slots.
            // Keep their separators verbatim, including a final empty slot.
            for _ in 0..255 {
                self.space();
                if !matches!(self.peek(), Some(b',' | b')')) {
                    self.expression(depth + 1)?;
                }
                if self.take(b')') { return Some(()); }
                if !self.take(b',') { return None; }
            }
            return None;
        }
        if raw.eq_ignore_ascii_case("TRUE") || raw.eq_ignore_ascii_case("FALSE") { return Some(()); }
        self.reference_or_range(start, raw, None)
    }

    // There is no evaluation or reordering, so operator precedence never
    // changes the translated string. Reject partial or ambiguous expressions.
    fn expression(&mut self, depth: usize) -> Option<()> {
        if depth >= 32 { return None; }
        loop {
            self.space();
            while self.take(b'+') || self.take(b'-') { self.space(); }
            self.term(depth)?;
            self.space();
            while self.take(b'%') { self.space(); }
            match self.peek() {
                Some(b'+' | b'-' | b'*' | b'/' | b'^' | b'&' | b'=') => self.offset += 1,
                Some(b'<') => {
                    self.offset += 1;
                    if !self.take(b'=') { self.take(b'>'); }
                }
                Some(b'>') => { self.offset += 1; self.take(b'='); }
                _ => return Some(()),
            }
        }
    }
}
