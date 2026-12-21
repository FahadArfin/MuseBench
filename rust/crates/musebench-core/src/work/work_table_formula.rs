//! Optional numeric preview for the current immutable Work table. The grammar
//! has no strings, names, external references or calls outside this module.
//! Row 1 contains headings. The saved values, editing and ordinary copy paths
//! always use the original cell, including its leading '='.
use super::{Cell, Format, Selection, Table, number};
use serde_json::Value;
use std::sync::Arc;

#[path = "work_table_formula_sheets.rs"]
mod sheets;
use sheets::{Book, Names, Region};

pub(super) const MAX_EXPRESSION: usize = 4096;
const MAX_NESTING: usize = 32;
const MAX_CRITERIA: usize = 16;
const MAX_CODE: usize = 512;
const MAX_CHAIN: usize = 256;
const MAX_CELL_STEPS: usize = 128_000;
const MAX_TOTAL_STEPS: usize = 1_000_000;
pub(super) const MAX_SOURCE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Name,
    Reference,
    Value,
    DivideByZero,
    NotFound,
    Number,
    Cycle,
    Limit,
}

impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::Syntax => "#ERROR!",
            Self::Name => "#NAME?",
            Self::Reference => "#REF!",
            Self::Value => "#VALUE!",
            Self::DivideByZero => "#DIV/0!",
            Self::NotFound => "#N/A",
            Self::Number => "#NUM!",
            Self::Cycle => "#CYCLE!",
            Self::Limit => "#LIMIT!",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Syntax => "Check the expression, parentheses and commas.",
            Self::Name => "Check the function name or cell reference. This function may not be supported.",
            Self::Reference => "Check the A1 address and the unique worksheet heading. Only visible worksheets in the same imported workbook are available.",
            Self::Value => "Check numeric operands and matching range sizes. Use ranges only where a function accepts them.",
            Self::DivideByZero => "Check for a zero divisor or an average with no matching numeric values.",
            Self::NotFound => "No exact numeric match was found in the lookup range.",
            Self::Number => "Check the numeric domain, rank, magnitude and nonzero literals too small to represent.",
            Self::Cycle => "This calculation depends on a circular reference.",
            Self::Limit => "Shorten the formula, dependency chain or ranges to fit the calculation limit.",
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn finite(value: f64) -> Result<f64> {
    value.is_finite().then_some(value).ok_or(Error::Number)
}

#[derive(Clone, Copy)]
enum Scalar {
    Blank,
    Empty,
    EmptyNull,
    Text,
    Number(f64),
}

impl Scalar {
    fn numeric(self) -> Result<f64> {
        match self {
            Self::Number(n) => Ok(n),
            Self::Blank | Self::Empty => Ok(0.0),
            Self::Text | Self::EmptyNull => Err(Error::Value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Sum,
    Average,
    Count,
    CountBlank,
    Min,
    Max,
    Product,
    GeometricMean,
    SumSquares,
    VarianceSample,
    VariancePopulation,
    StdDevSample,
    StdDevPopulation,
    Median,
    SumProduct,
    Large,
    Small,
}

impl Function {
    pub const ALL: [Self; 6] = [
        Self::Sum, Self::Average, Self::Count, Self::Min, Self::Max, Self::Product,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sum => "SUM",
            Self::Average => "AVERAGE",
            Self::Count => "COUNT",
            Self::CountBlank => "COUNTBLANK",
            Self::Min => "MIN",
            Self::Max => "MAX",
            Self::Product => "PRODUCT",
            Self::GeometricMean => "GEOMEAN",
            Self::SumSquares => "SUMSQ",
            Self::VarianceSample => "VAR.S",
            Self::VariancePopulation => "VAR.P",
            Self::StdDevSample => "STDEV.S",
            Self::StdDevPopulation => "STDEV.P",
            Self::Median => "MEDIAN",
            Self::SumProduct => "SUMPRODUCT",
            Self::Large => "LARGE",
            Self::Small => "SMALL",
        }
    }

    fn parse(name: &str) -> Result<Self> {
        Self::ALL.into_iter().find(|f| name.eq_ignore_ascii_case(f.name())).ok_or(Error::Name)
    }
}

// Compensated, dynamically scaled accumulation keeps cancellation terms and
// permits finite averages even when an intermediate unscaled sum overflows.
// The evaluator step limit bounds both the number of additions and rescalings.
#[derive(Clone, Copy, Default)]
struct StableSum { sum: f64, correction: f64, scale: i32 }

impl StableSum {
    fn add(&mut self, n: f64) -> Result<()> {
        loop {
            let x = n * 0.5_f64.powi(self.scale);
            // A scaled subnormal can lose low bits (or vanish entirely).
            // Fail closed rather than silently changing an operand.
            if x * 2_f64.powi(self.scale) != n { return Err(Error::Number); }
            let total = self.sum + x;
            let correction = if total.is_finite() {
                let residual = if self.sum.abs() >= x.abs() {
                    (self.sum - total) + x
                } else { (x - total) + self.sum };
                self.correction + residual
            } else { f64::INFINITY };
            if total.is_finite() && correction.is_finite() {
                self.sum = total;
                self.correction = correction;
                return Ok(());
            }
            // At most log2(MAX_CELL_STEPS) rescalings are needed for finite
            // inputs, but retain a defensive bound independent of that limit.
            if self.scale >= 32 { return Err(Error::Number); }
            let half_sum = self.sum * 0.5;
            let half_correction = self.correction * 0.5;
            if half_sum * 2. != self.sum || half_correction * 2. != self.correction {
                return Err(Error::Number);
            }
            self.sum = half_sum;
            self.correction = half_correction;
            self.scale += 1;
        }
    }

    fn result(self, divisor: usize) -> Result<f64> {
        let divisor = divisor as f64;
        let sum = self.sum / divisor;
        let correction = self.correction / divisor;
        // Division before restoring the scale can round away bits that the
        // later multiplication cannot recover. Do not return that value.
        if self.scale > 0 && [(self.sum, sum), (self.correction, correction)].into_iter()
            .any(|(before, after)| before != 0. && (after == 0. || after.is_subnormal())) {
            return Err(Error::Number);
        }
        let mut value = finite(sum + correction)?;
        for _ in 0..self.scale { value = finite(value * 2.)?; }
        Ok(value)
    }
}

// Center before scaling so that adjacent numbers with a large common
// offset remain distinguishable. The midpoint also keeps each difference
// finite when the range spans both ends of f64. Standard deviation can be
// representable even when its variance would overflow.
fn dispersion(numbers: &[f64], sample: bool, root: bool) -> Result<f64> {
    if numbers.len() <= usize::from(sample) {
        return Err(Error::DivideByZero);
    }
    let (lo, hi) = numbers.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &n| {
        (lo.min(n), hi.max(n))
    });
    let origin = lo.midpoint(hi);
    let scale = (origin - lo).max(hi - origin);
    if scale == 0.0 {
        return Ok(0.0);
    }
    let normalized = |&n: &f64| (n - origin) / scale;
    let mut sum = StableSum::default();
    for value in numbers.iter().map(normalized) {
        sum.add(value)?;
    }
    let mean = sum.result(numbers.len())?;
    let mut squares = StableSum::default();
    for value in numbers.iter().map(normalized) {
        squares.add((value - mean).powi(2))?;
    }
    let variance = squares.result(numbers.len() - usize::from(sample))?;
    if root {
        finite(variance.sqrt() * scale)
    } else {
        finite(variance * scale * scale)
    }
}

struct Aggregate {
    function: Function,
    count: usize,
    value: f64,
    stable: StableSum,
    stable_used: bool,
    numbers: Vec<f64>,
    shape: Option<(usize, usize)>,
    position: usize,
}

impl Aggregate {
    fn add(&mut self, value: Scalar, strict_numeric: bool, portable_numeric: bool) -> Result<()> {
        if self.function == Function::CountBlank {
            if matches!(value, Scalar::Empty | Scalar::EmptyNull) { self.count += 1; }
            return Ok(());
        }
        // Text and blanks are omitted, including when a range starts on row 1.
        let Scalar::Number(n) = value else { return Ok(()) };
        if strict_numeric && n.is_subnormal() { return Err(Error::Number); }
        if self.function == Function::GeometricMean {
            if n <= 0. { return Err(Error::Number); }
            if self.count == 0 { self.value = n; }
            self.stable.add(finite(n.ln())?)?;
            self.count += 1;
            return Ok(());
        }
        if matches!(self.function, Function::Median | Function::Large | Function::Small
            | Function::VarianceSample | Function::VariancePopulation
            | Function::StdDevSample | Function::StdDevPopulation) {
            // Each stored value consumes an evaluator step; both per-cell and
            // workbook-wide step budgets bound storage across suspended frames.
            if self.numbers.len() >= MAX_CELL_STEPS { return Err(Error::Limit); }
            self.numbers.push(n);
            self.count += 1;
            return Ok(());
        }
        // Workbook validation also computes the local result, but retains the
        // prior arithmetic and intermediate checks for its portable result.
        if matches!(self.function, Function::Sum | Function::Average) {
            self.stable.add(n)?;
            self.stable_used = true;
            if !portable_numeric {
                self.count += 1;
                return Ok(());
            }
        }
        self.value = finite(match self.function {
            Function::Count | Function::CountBlank | Function::GeometricMean | Function::Median | Function::SumProduct | Function::Large | Function::Small
            | Function::VarianceSample | Function::VariancePopulation
            | Function::StdDevSample | Function::StdDevPopulation => 0.0,
            Function::SumSquares => finite(self.value + finite(n * n)?)?,
            _ if self.count == 0 => n,
            Function::Min => self.value.min(n),
            Function::Max => self.value.max(n),
            Function::Product => self.value * n,
            Function::Sum | Function::Average => self.value + n,
        })?;
        if strict_numeric && self.value.is_subnormal() { return Err(Error::Number); }
        self.count += 1;
        Ok(())
    }

    fn finish(mut self, portable_numeric: bool) -> Result<f64> {
        if portable_numeric && self.stable_used {
            let divisor = if matches!(self.function, Function::Average) { self.count } else { 1 };
            let portable = finite(self.value / divisor as f64)?;
            if self.stable.result(divisor)? != portable { return Err(Error::Number); }
            return Ok(portable);
        }
        match self.function {
            Function::GeometricMean if self.count == 0 => Err(Error::Number),
            Function::GeometricMean if self.count == 1 => Ok(self.value),
            Function::GeometricMean => {
                let value = finite(self.stable.result(self.count)?.exp())?;
                if value == 0. { Err(Error::Number) } else { Ok(value) }
            },
            Function::SumProduct => {
                let mut sum = StableSum::default();
                for n in self.numbers { sum.add(n)?; }
                sum.result(1)
            },
            Function::Sum if self.stable_used => self.stable.result(1),
            Function::VarianceSample => dispersion(&self.numbers, true, false),
            Function::VariancePopulation => dispersion(&self.numbers, false, false),
            Function::StdDevSample => dispersion(&self.numbers, true, true),
            Function::StdDevPopulation => dispersion(&self.numbers, false, true),
            Function::Median if self.count == 0 => Err(Error::Number),
            Function::Median => {
                self.numbers.sort_unstable_by(f64::total_cmp);
                let middle = self.count / 2;
                if self.count % 2 == 1 { Ok(self.numbers[middle]) }
                else {
                    let a = self.numbers[middle - 1];
                    let b = self.numbers[middle];
                    // The standard midpoint handles overflow and performs
                    // the final rounding correctly even for subnormal inputs.
                    finite(a.midpoint(b))
                }
            },
            Function::Average if self.count == 0 => Err(Error::DivideByZero),
            Function::Average if self.stable_used => self.stable.result(self.count),
            Function::Average => finite(self.value / self.count as f64),
            Function::Count | Function::CountBlank => Ok(self.count as f64),
            _ => Ok(self.value),
        }
    }
}

#[derive(Clone, Copy)]
enum Numeric {
    Abs, Int, Sign, Sqrt, Even, Odd, Mod, Quotient, Round, RoundUp, RoundDown, Power, Trunc, Exp, Ln, Log10,
}

impl Numeric {
    fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "ABS" => Self::Abs,
            "INT" => Self::Int,
            "SIGN" => Self::Sign,
            "SQRT" => Self::Sqrt,
            "EVEN" => Self::Even,
            "ODD" => Self::Odd,
            "MOD" => Self::Mod,
            "QUOTIENT" => Self::Quotient,
            "ROUND" => Self::Round,
            "ROUNDUP" => Self::RoundUp,
            "ROUNDDOWN" => Self::RoundDown,
            "POWER" => Self::Power,
            "TRUNC" => Self::Trunc,
            "EXP" => Self::Exp,
            "LN" => Self::Ln,
            "LOG10" => Self::Log10,
            _ => return None,
        })
    }

    fn binary(self) -> bool { matches!(self, Self::Mod | Self::Quotient | Self::Round | Self::RoundUp | Self::RoundDown | Self::Power | Self::Trunc) }

    fn apply(self, n: f64, rhs: f64) -> Result<f64> {
        finite(match self {
            Self::Abs => n.abs(),
            Self::Int => n.floor(),
            Self::Sign => if n == 0. { 0. } else { n.signum() },
            Self::Sqrt => n.sqrt(),
            Self::Even | Self::Odd => {
                // Move away from zero to the requested integer parity. When
                // the next odd integer cannot be represented, fail closed.
                let magnitude = n.abs().ceil();
                let parity = if matches!(self, Self::Odd) { 1. } else { 0. };
                let rounded = if magnitude % 2. == parity { magnitude } else {
                    let next = magnitude + 1.;
                    if !next.is_finite() || next == magnitude { return Err(Error::Number); }
                    next
                };
                if n < 0. { -rounded } else { rounded }
            },
            Self::Exp => n.exp(),
            Self::Ln | Self::Log10 if n <= 0. => return Err(Error::Number),
            Self::Ln => n.ln(),
            Self::Log10 => n.log10(),
            Self::Mod => {
                if rhs == 0. { return Err(Error::DivideByZero); }
                let rem = n % rhs;
                if rem != 0. && rem.is_sign_negative() != rhs.is_sign_negative() {
                    rem + rhs
                } else { rem }
            }
            Self::Quotient => {
                if rhs == 0. { return Err(Error::DivideByZero); }
                finite(n / rhs)?.trunc()
            }
            Self::Round => round_decimal(n, rhs, 0)?,
            Self::RoundUp => round_decimal(n, rhs, 1)?,
            Self::RoundDown | Self::Trunc => round_decimal(n, rhs, -1)?,
            Self::Power if n == 0. && rhs < 0. => return Err(Error::DivideByZero),
            Self::Power => n.powf(rhs),
        })
    }
}

// Use the shortest round-tripping decimal before rounding ties away from
// zero. Multiplying a binary float by 100 first can turn 1.005 into 1.00.
fn round_decimal(n: f64, places: f64, mode: i8) -> Result<f64> {
    if n == 0. || places >= 340. { return Ok(n); }
    if places <= -310. { return if mode == 1 && n != 0. { Err(Error::Number) } else { Ok(0.) }; }
    let places = places.trunc() as i32;
    let decimal = format!("{:e}", n.abs());
    let (significand, exponent) = decimal.split_once('e').ok_or(Error::Number)?;
    let digits = significand.replace('.', "");
    let keep = exponent.parse::<i32>().map_err(|_| Error::Number)? + 1 + places;
    if keep < 0 {
        return if mode == 1 { finite(format!("1e{}", -places).parse::<f64>().map_err(|_| Error::Number)?.copysign(n)) } else { Ok(0.) };
    }
    let keep = keep as usize;
    if keep >= digits.len() { return Ok(n); }
    let whole = if keep == 0 { 0 } else {
        digits[..keep].parse::<u64>().map_err(|_| Error::Number)?
    };
    let increment = match mode {
        1 => digits.as_bytes()[keep..].iter().any(|digit| *digit != b'0'),
        -1 => false,
        _ => digits.as_bytes()[keep] >= b'5',
    };
    let rounded = whole + u64::from(increment);
    let value = format!("{rounded}e{}", -places).parse::<f64>().map_err(|_| Error::Number)?;
    finite(value.copysign(n))
}

#[derive(Clone, Copy)]
enum Comparison {
    Equal, NotEqual, Less, LessEqual, Greater, GreaterEqual,
}

impl Comparison {
    fn apply(self, left: f64, right: f64) -> f64 {
        let matches = match self {
            Self::Equal => left == right,
            Self::NotEqual => left != right,
            Self::Less => left < right,
            Self::LessEqual => left <= right,
            Self::Greater => left > right,
            Self::GreaterEqual => left >= right,
        };
        if matches { 1.0 } else { 0.0 }
    }
}

include!("work_table_lookup.rs");

#[cfg(test)]
#[path = "work_table_lookup_tests.rs"]
mod lookup_tests;

#[derive(Clone, Copy)]
enum ConditionalAggregate { Count, Sum, Average }

#[derive(Clone, Copy)]
enum Op {
    Literal(f64),
    Read(Region, Cell),
    Negate,
    Percent,
    Binary(u8),
    Compare(Comparison),
    Catch(usize),
    EndCatch,
    JumpIfFalse(usize),
    Jump(usize),
    RequireNumber,
    IsNumber,
    Lookup(Lookup, Region, Selection),
    XLookup(ExactLookup),
    Numeric(Numeric),
    Start(Function),
    AddArgument,
    AddRange(Region, Selection),
    Finish,
    FinishRank,
    ConditionalAggregate(ConditionalAggregate, Comparison, Region, Selection, Region, Selection),
    MultiStart(ConditionalAggregate, Region, Selection, usize),
    MultiRange(Region, Selection, Comparison),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormulaMode {
    Local,
    Workbook,
    EditedWorkbook,
}

impl FormulaMode {
    fn admits(self, function: Numeric) -> bool {
        match function {
            Numeric::Trunc | Numeric::Even | Numeric::Odd => self != Self::Workbook,
            Numeric::RoundUp | Numeric::Power | Numeric::Exp | Numeric::Ln | Numeric::Log10 => {
                self == Self::Local
            }
            _ => true,
        }
    }
}

/// Compile one expression into a short sequence of local operations. No
/// dependency is followed until the entire expression passes the grammar.
struct Parser<'a> {
    input: &'a str,
    offset: usize,
    region: Region,
    names: Option<&'a Names>,
    code: Vec<Op>,
    references: Option<Vec<Reference>>,
    mode: FormulaMode,
}

impl<'a> Parser<'a> {
    #[cfg(test)]
    fn parse(input: &'a str, last: Cell, conditionals: bool) -> Result<Vec<Op>> {
        Self::scoped(input, Region { base: 0, last }, None, false, conditionals)
            .map(|parser| parser.code)
    }

    fn scoped(input: &'a str, region: Region, names: Option<&'a Names>, collect: bool, conditionals: bool) -> Result<Self> {
        let mode = if conditionals { FormulaMode::Local } else { FormulaMode::Workbook };
        Self::scoped_mode(input, region, names, collect, mode)
    }

    fn scoped_mode(input: &'a str, region: Region, names: Option<&'a Names>, collect: bool, mode: FormulaMode) -> Result<Self> {
        if input.len() > MAX_EXPRESSION { return Err(Error::Limit); }
        if names.is_none() && !input.is_ascii() { return Err(Error::Syntax); }
        let mut p = Self {
            input, offset: 0, region, names, code: Vec::new(), references: collect.then(Vec::new), mode,
        };
        p.expression(0, 0)?;
        p.space();
        if p.peek().is_some() { return Err(Error::Syntax); }
        Ok(p)
    }

    fn emit(&mut self, op: Op) -> Result<()> {
        if self.code.len() == MAX_CODE { return Err(Error::Limit); }
        self.code.push(op);
        Ok(())
    }

    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.offset).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        if self.peek() != Some(byte) { return false; }
        self.offset += 1;
        true
    }

    fn space(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.offset += 1;
        }
    }

    fn digits(&mut self) -> &'a str {
        let start = self.offset;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.offset += 1;
        }
        &self.input[start..self.offset]
    }

    fn letters(&mut self) -> &'a str {
        let start = self.offset;
        while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
            self.offset += 1;
        }
        &self.input[start..self.offset]
    }

    fn literal(&mut self) -> Result<()> {
        let start = self.offset;
        let integer = self.digits();
        let fraction = if self.take(b'.') { self.digits() } else { "" };
        if integer.is_empty() && fraction.is_empty() { return Err(Error::Syntax); }
        if self.take(b'E') || self.take(b'e') {
            if !self.take(b'-') { self.take(b'+'); }
            if self.digits().is_empty() { return Err(Error::Syntax); }
        }
        let literal = &self.input[start..self.offset];
        let value = literal.parse::<f64>().map_err(|_| Error::Syntax)?;
        let mantissa = literal.split(['e', 'E']).next().ok_or(Error::Syntax)?;
        if value == 0. && mantissa.bytes().any(|b| matches!(b, b'1'..=b'9')) { return Err(Error::Number); }
        self.emit(Op::Literal(finite(value)?))
    }

    fn reference(&mut self, default: Region) -> Result<(Region, Cell, bool)> {
        let token = self.offset;
        let mut region = default;
        if let Some(names) = self.names {
            if let Some((length, target)) = sheets::qualifier(&self.input[self.offset..], names)? {
                self.offset += length;
                region = target;
            }
        }
        let start = self.offset;
        let column_fixed = self.take(b'$');
        let letters = self.letters();
        let row_fixed = self.take(b'$');
        let digits = self.digits();
        if digits.is_empty() && !letters.is_empty() { return Err(Error::Name); }
        let cell = Cell {
            column: Cell::parse_column(letters).ok_or(Error::Reference)?,
            row: Cell::parse_row(digits).ok_or(Error::Reference)?,
        };
        if cell.column > region.last.column || cell.row > region.last.row {
            return Err(Error::Reference);
        }
        if let Some(references) = &mut self.references {
            references.push(Reference { tracks_active: region.base == 0, last: region.last, start, end: self.offset, cell, column_fixed, row_fixed });
        }
        Ok((region, cell, start != token))
    }

    fn expression(&mut self, min_bp: u8, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        self.space();
        match self.peek().ok_or(Error::Syntax)? {
            sign @ (b'+' | b'-') => {
                self.offset += 1;
                self.expression(5, depth + 1)?;
                if sign == b'-' { self.emit(Op::Negate)?; }
            }
            b'(' => {
                self.offset += 1;
                self.expression(0, depth + 1)?;
                self.space();
                if !self.take(b')') { return Err(Error::Syntax); }
            }
            b'0'..=b'9' | b'.' => self.literal()?,
            b'A'..=b'Z' | b'a'..=b'z' | b'$' | b'\'' | b'_' | 128..=255 => {
                let start = self.offset;
                if self.mode == FormulaMode::Local {
                    while self.peek().is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.')) {
                        self.offset += 1;
                    }
                } else {
                    self.letters();
                    self.digits();
                }
                let name = &self.input[start..self.offset];
                self.space();
                if self.take(b'(') {
                    if let Some(kind) = Lookup::parse(name).filter(|_| self.mode == FormulaMode::Local) {
                        self.lookup_call(kind, depth + 1)?;
                    } else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("ISNUMBER") {
                        self.space();
                        let (region, cell, _) = self.reference(self.region)?;
                        self.space();
                        if !self.take(b')') { return Err(Error::Syntax); }
                        self.emit(Op::Read(region, cell))?;
                        self.emit(Op::IsNumber)?;
                    } else if self.mode == FormulaMode::Local && (name.eq_ignore_ascii_case("COUNTIFS") || name.eq_ignore_ascii_case("SUMIFS") || name.eq_ignore_ascii_case("AVERAGEIFS")) {
                        let kind = if name.eq_ignore_ascii_case("COUNTIFS") { ConditionalAggregate::Count } else if name.eq_ignore_ascii_case("SUMIFS") { ConditionalAggregate::Sum } else { ConditionalAggregate::Average };
                        self.multi_call(kind, depth + 1)?;
                    } else if self.mode == FormulaMode::Local && (name.eq_ignore_ascii_case("COUNTIF") || name.eq_ignore_ascii_case("SUMIF") || name.eq_ignore_ascii_case("AVERAGEIF")) {
                        let kind = if name.eq_ignore_ascii_case("COUNTIF") { ConditionalAggregate::Count } else if name.eq_ignore_ascii_case("SUMIF") { ConditionalAggregate::Sum } else { ConditionalAggregate::Average };
                        self.conditional_aggregate_call(kind, depth + 1)?;
                    } else if self.mode == FormulaMode::Local && (name.eq_ignore_ascii_case("LARGE") || name.eq_ignore_ascii_case("SMALL")) {
                        self.rank_call(if name.eq_ignore_ascii_case("LARGE") { Function::Large } else { Function::Small }, depth + 1)?;
                    } else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("COUNTBLANK") {
                        self.countblank_call(depth + 1)?;
                    } else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("SUMPRODUCT") {
                        self.sumproduct_call(depth + 1)?;
                    } else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("IFERROR") {
                        self.iferror_call(depth + 1)?;
                    } else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("IF") {
                        self.if_call(depth + 1)?;
                    } else if let Some(function) = Numeric::parse(name).filter(|f| self.mode.admits(*f)) {
                        self.expression(0, depth + 1)?;
                        if function.binary() {
                            if self.take(b',') {
                                self.expression(0, depth + 1)?;
                            } else if matches!(function, Numeric::Trunc) {
                                self.emit(Op::Literal(0.0))?;
                            } else { return Err(Error::Syntax); }
                        }
                        if !self.take(b')') { return Err(Error::Syntax); }
                        self.emit(Op::Numeric(function))?;
                    } else {
                        let function = if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("MEDIAN") { Function::Median }
                            else if self.mode == FormulaMode::Local && name.eq_ignore_ascii_case("SUMSQ") { Function::SumSquares }
                            else if self.mode == FormulaMode::Local {
                                match name.to_ascii_uppercase().as_str() {
                                    "GEOMEAN" => Function::GeometricMean,
                                    "VAR" | "VAR.S" | "_XLFN.VAR.S" => Function::VarianceSample,
                                    "VARP" | "VAR.P" | "_XLFN.VAR.P" => Function::VariancePopulation,
                                    "STDEV" | "STDEV.S" | "_XLFN.STDEV.S" => Function::StdDevSample,
                                    "STDEVP" | "STDEV.P" | "_XLFN.STDEV.P" => Function::StdDevPopulation,
                                    _ => Function::parse(name)?,
                                }
                            } else { Function::parse(name)? };
                        self.call(function, depth + 1)?;
                    }
                } else {
                    self.offset = start;
                    let (region, cell, _) = self.reference(self.region)?;
                    self.emit(Op::Read(region, cell))?;
                }
            }
            b'[' => return Err(Error::Reference),
            _ => return Err(Error::Syntax),
        }
        loop {
            self.space();
            if self.take(b'%') {
                self.emit(Op::Percent)?;
                continue;
            }
            let Some(op) = self.peek() else { break };
            let (left, right) = match op {
                b'+' | b'-' => (1, 2),
                b'*' | b'/' => (3, 4),
                b'^' => (5, 5),
                b':' => return Err(Error::Value),
                _ => break,
            };
            if left < min_bp { break; }
            self.offset += 1;
            self.expression(right, depth + 1)?;
            self.emit(Op::Binary(op))?;
        }
        // Comparisons bind less tightly than arithmetic. A second comparison
        // at this level is a syntax error unless explicitly parenthesized.
        if self.mode == FormulaMode::Local && min_bp == 0 {
            if let Some((comparison, length)) = self.comparison() {
                self.offset += length;
                self.expression(1, depth + 1)?;
                self.emit(Op::Compare(comparison))?;
            }
        }
        Ok(())
    }

    fn comparison(&self) -> Option<(Comparison, usize)> {
        use Comparison::*;
        Some(match &self.input.as_bytes()[self.offset..] {
            [b'<', b'>', ..] => (NotEqual, 2),
            [b'<', b'=', ..] => (LessEqual, 2),
            [b'>', b'=', ..] => (GreaterEqual, 2),
            [b'=', ..] => (Equal, 1),
            [b'<', ..] => (Less, 1),
            [b'>', ..] => (Greater, 1),
            _ => return None,
        })
    }

    fn reference_range(&mut self) -> Result<(Region, Selection)> {
        self.space();
        let (region, first, qualified) = self.reference(self.region)?;
        self.space();
        let last = if self.take(b':') {
            self.space();
            let (other, last, repeated) = self.reference(region)?;
            if other != region || (repeated && !qualified) { return Err(Error::Reference); }
            last
        } else { first };
        self.space();
        Ok((region, Selection::between(first, last)))
    }

    // Numeric expressions mean equality. Quoted criteria accept only a numeric
    // comparator literal; general string and wildcard criteria are unsupported. Optional value ranges must match exactly.
    fn numeric_criterion(&mut self, depth: usize) -> Result<Comparison> {
        self.space();
        let comparison = if self.take(b'"') {
            let (comparison, length) = self.comparison().ok_or(Error::Syntax)?;
            self.offset += length;
            let start = self.offset;
            if !self.take(b'-') { self.take(b'+'); }
            let before = self.digits();
            let after = if self.take(b'.') { self.digits() } else { "" };
            if before.is_empty() && after.is_empty() { return Err(Error::Syntax); }
            if self.take(b'e') || self.take(b'E') {
                if !self.take(b'-') { self.take(b'+'); }
                if self.digits().is_empty() { return Err(Error::Syntax); }
            }
            let end = self.offset;
            if !self.take(b'"') { return Err(Error::Syntax); }
            let literal = &self.input[start..end];
            let n = literal.parse::<f64>().map_err(|_| Error::Syntax)?;
            let mantissa = literal.split(['e', 'E']).next().ok_or(Error::Syntax)?;
            if n == 0. && mantissa.bytes().any(|b| matches!(b, b'1'..=b'9')) { return Err(Error::Number); }
            self.emit(Op::Literal(finite(n)?))?;
            self.space();
            comparison
        } else {
            self.expression(0, depth)?;
            Comparison::Equal
        };
        Ok(comparison)
    }

    fn conditional_aggregate_call(&mut self, kind: ConditionalAggregate, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        let (region, range) = self.reference_range()?;
        if !self.take(b',') { return Err(Error::Syntax); }
        let comparison = self.numeric_criterion(depth)?;
        let (other, values) = if self.take(b',') {
            if matches!(kind, ConditionalAggregate::Count) { return Err(Error::Syntax); }
            self.reference_range()?
        } else { (region, range) };
        if !self.take(b')') { return Err(Error::Syntax); }
        if range.end.row - range.start.row != values.end.row - values.start.row
            || range.end.column - range.start.column != values.end.column - values.start.column {
            return Err(Error::Value);
        }
        self.emit(Op::ConditionalAggregate(kind, comparison, region, range, other, values))
    }

    fn multi_call(&mut self, kind: ConditionalAggregate, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        let output = if matches!(kind, ConditionalAggregate::Count) { None } else {
            let value = self.reference_range()?;
            if !self.take(b',') { return Err(Error::Syntax); }
            Some(value)
        };
        let mut pairs = Vec::new();
        loop {
            if pairs.len() == MAX_CRITERIA { return Err(Error::Limit); }
            let (region, range) = self.reference_range()?;
            if !self.take(b',') { return Err(Error::Syntax); }
            let comparison = self.numeric_criterion(depth)?;
            pairs.push((region, range, comparison));
            if self.take(b')') { break; }
            if !self.take(b',') { return Err(Error::Syntax); }
        }
        let (region, range) = output.unwrap_or((pairs[0].0, pairs[0].1));
        let shape = (range.end.row - range.start.row, range.end.column - range.start.column);
        if pairs.iter().any(|(_, r, _)| (r.end.row - r.start.row, r.end.column - r.start.column) != shape) {
            return Err(Error::Value);
        }
        self.emit(Op::MultiStart(kind, region, range, pairs.len()))?;
        for (region, range, comparison) in pairs { self.emit(Op::MultiRange(region, range, comparison))?; }
        Ok(())
    }

    fn rank_call(&mut self, function: Function, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        self.emit(Op::Start(function))?;
        let (region, range) = self.reference_range()?;
        self.emit(Op::AddRange(region, range))?;
        if !self.take(b',') { return Err(Error::Syntax); }
        self.expression(0, depth)?;
        if !self.take(b')') { return Err(Error::Syntax); }
        self.emit(Op::FinishRank)
    }

    // Count raw empty cells in a reference range; whitespace and numeric zero
    // are not empty. Formula results remain governed by the numeric grammar.
    fn countblank_call(&mut self, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        let (region, range) = self.reference_range()?;
        if !self.take(b')') { return Err(Error::Syntax); }
        self.emit(Op::Start(Function::CountBlank))?;
        self.emit(Op::AddRange(region, range))?;
        self.emit(Op::Finish)
    }

    // Local SUMPRODUCT accepts only complete rectangular reference arguments.
    fn sumproduct_call(&mut self, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        self.emit(Op::Start(Function::SumProduct))?;
        loop {
            let (region, range) = self.reference_range()?;
            self.emit(Op::AddRange(region, range))?;
            if self.take(b')') { break; }
            if !self.take(b',') { return Err(Error::Syntax); }
        }
        self.emit(Op::Finish)
    }

    fn iferror_call(&mut self, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        let catch = self.code.len();
        self.emit(Op::Catch(0))?;
        self.expression(0, depth)?;
        self.emit(Op::RequireNumber)?;
        if !self.take(b',') { return Err(Error::Syntax); }
        self.emit(Op::EndCatch)?;
        let join = self.code.len();
        self.emit(Op::Jump(0))?;
        self.code[catch] = Op::Catch(self.code.len());
        self.expression(0, depth)?;
        if !self.take(b')') { return Err(Error::Syntax); }
        self.emit(Op::RequireNumber)?;
        self.code[join] = Op::Jump(self.code.len());
        Ok(())
    }

    fn if_call(&mut self, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        // Parse every branch under the same grammar and reference limits.
        // Forward-only jumps make only the selected numeric branch a dependency.
        self.expression(0, depth)?;
        if !self.take(b',') { return Err(Error::Syntax); }
        let branch = self.code.len();
        self.emit(Op::JumpIfFalse(0))?;
        self.expression(0, depth)?;
        if !self.take(b',') { return Err(Error::Syntax); }
        let join = self.code.len();
        self.emit(Op::Jump(0))?;
        self.code[branch] = Op::JumpIfFalse(self.code.len());
        self.expression(0, depth)?;
        if !self.take(b')') { return Err(Error::Syntax); }
        self.code[join] = Op::Jump(self.code.len());
        self.emit(Op::RequireNumber)
    }

    fn call(&mut self, function: Function, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING { return Err(Error::Limit); }
        self.emit(Op::Start(function))?;
        loop {
            self.space();
            let mark = self.references.as_ref().map_or(0, Vec::len);
            let start = self.offset;
            // A range must be a complete argument. Scalar arguments may
            // themselves use references, arithmetic or nested aggregates.
            let range = if let Ok((region, first, qualified)) = self.reference(self.region) {
                self.space();
                if self.take(b':') {
                    self.space();
                    let (other, last, repeated) = self.reference(region)?;
                    if other != region || (repeated && !qualified) { return Err(Error::Reference); }
                    Some((region, Selection::between(first, last)))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((region, range)) = range {
                self.emit(Op::AddRange(region, range))?;
            } else {
                // An initial A1 token may have been a scalar argument. The
                // expression parser will consume it again after rewinding.
                if let Some(references) = &mut self.references {
                    references.truncate(mark);
                }
                self.offset = start;
                self.expression(0, depth)?;
                self.emit(Op::AddArgument)?;
            }
            self.space();
            if self.take(b')') { break; }
            if !self.take(b',') { return Err(Error::Syntax); }
        }
        self.emit(Op::Finish)
    }
}

struct Reference {
    tracks_active: bool,
    last: Cell,
    start: usize,
    end: usize,
    cell: Cell,
    column_fixed: bool,
    row_fixed: bool,
}

#[cfg(test)]
#[test]
fn numeric_functions_use_the_bounded_table_evaluator() {
    let eval = |input: &str| -> Result<f64> {
        let code = Parser::parse(input, Cell { row: 2, column: 0 }, true)?;
        let slots = [
            Slot::Plain(Scalar::Text),
            Slot::Plain(Scalar::Number(-2.5)),
            Slot::Plain(Scalar::Number(4.)),
        ];
        let mut budget = MAX_TOTAL_STEPS;
        match Frame::new(3, code, false).advance(&slots, &mut budget)? {
            Progress::Complete(n) => Ok(n),
            Progress::Need(_) => panic!("all dependencies should be present"),
        }
    };
    assert_eq!(eval("SUM(10000000000000000,1,-10000000000000000)"), Ok(1.));
    assert_eq!(eval("AVERAGE(1e308,1e308)"), Ok(1e308));
    assert_eq!(eval("SUM(1e308,1e308,-1e308)"), Ok(1e308));
    assert_eq!(eval("SUM(1e308,1e308,-1e308,-1e308,5e-324)"), Err(Error::Number));
    assert_eq!(eval("SUM(1e308,5e-324,1e308,-1e308,-1e308)"), Err(Error::Number));
    assert_eq!(eval("IFERROR(SUM(1e308,1e308,-1e308,-1e308,5e-324),7)"), Ok(7.));
    assert_eq!(eval("AVERAGE(1e308,1e308,-1e308,-1e308,1e-323,1e-323)"), Err(Error::Number));
    assert_eq!(eval("SUM(1e308,1e308)"), Err(Error::Number));
    assert_eq!(eval("AVERAGE(10000000000000000,1,-10000000000000000)"), Ok(1. / 3.));
    assert_eq!(eval("SUMSQ(A2:A3)"), Ok(22.25));
    assert_eq!(eval("VAR(A1:A3)"), Ok(21.125));
    assert_eq!(eval("VAR.P(A1:A3)"), Ok(10.5625));
    assert_eq!(eval("STDEVP(A1:A3)"), Ok(3.25));
    assert_eq!(eval("stdev.s(1,2,3)"), Ok(1.));
    assert_eq!(eval("_xlfn.STDEV.P(1e308,-1e308)"), Ok(1e308));
    assert_eq!(eval("VARP(1e308,-1e308)"), Err(Error::Number));
    assert_eq!(eval("VAR.P(10000000000000000,10000000000000002)"), Ok(1.));
    assert_eq!(eval("VAR.S(1)"), Err(Error::DivideByZero));
    assert_eq!(eval("IFERROR(STDEV(A1:A2),42)"), Ok(42.));
    assert_eq!(eval("STDEV.P(A3)"), Ok(0.));
    assert!(eval("VAR.UNKNOWN(1,2)").is_err());
    assert!(Parser::parse("STDEV(1,2)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("sumsq(A1,3,-4)"), Ok(25.));
    assert_eq!(eval("SUMSQ(A1)"), Ok(0.));
    assert_eq!(eval("SUMSQ(1e200)"), Err(Error::Number));
    assert!(Parser::parse("SUMSQ(A2:A3)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("SUM(ABS(A2),int(A2),SQRT(A3),SIGN(A2))"), Ok(0.5));
    assert_eq!(eval("round( SUM(A2:A3) , 0 )"), Ok(2.));
    assert_eq!(eval("ROUND(-1.005, 2)"), Ok(-1.01));
    assert_eq!(eval("ROUNDUP(-1.001, 2)"), Ok(-1.01));
    assert_eq!(eval("ROUNDDOWN(-125, -1)"), Ok(-120.));
    assert!(Parser::parse("ROUNDDOWN(-125,-1)", Cell { row: 2, column: 0 }, false).is_ok());
    assert!(Parser::parse("ROUNDUP(1,1)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("ROUNDUP(0.001, 1)"), Ok(0.1));
    assert_eq!(eval("ROUNDDOWN(1.999, 2)"), Ok(1.99));
    assert_eq!(eval("ROUND(125, -1)"), Ok(130.));
    assert_eq!(eval("ROUND(0.0049, 2)"), Ok(0.));
    assert_eq!(eval("LARGE(A1:A3,1)"), Ok(4.));
    assert_eq!(eval("SMALL(A2:A3,2.9)"), Ok(4.));
    assert_eq!(eval("LARGE(A2:A3,0)"), Err(Error::Number));
    assert_eq!(eval("SMALL(A2:A3,3)"), Err(Error::Number));
    assert_eq!(eval("SMALL(A1,1)"), Err(Error::Number));
    assert!(Parser::parse("LARGE(A2:A3,1)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("COUNTIFS(A2:A3,-1e-999)"), Err(Error::Number));
    assert_eq!(eval("COUNTIFS(A2:A3,+1e-999)"), Err(Error::Number));
    assert_eq!(eval("COUNTIFS(A2:A3,-0e-999)"), Ok(0.));
    assert_eq!(eval(r#"COUNTIFS(A1:A3,">0",A1:A3,"<=4")"#), Ok(1.));
    assert_eq!(eval(r#"SUMIFS(A2:A3,A2:A3,">0")"#), Ok(4.));
    assert_eq!(eval(r#"AVERAGEIFS(A2:A3,A2:A3,"<0")"#), Ok(-2.5));
    assert_eq!(eval("AVERAGEIFS(A2:A3,A2:A3,7)"), Err(Error::DivideByZero));
    assert_eq!(eval("COUNTIFS(A2:A3,4,A2,4)"), Err(Error::Value));
    assert!(Parser::parse("COUNTIFS(A2:A3,4)", Cell { row: 2, column: 0 }, false).is_err());
    let too_many = format!("COUNTIFS({})", vec!["A2,1"; MAX_CRITERIA + 1].join(","));
    assert_eq!(eval(&too_many), Err(Error::Limit));
    assert_eq!(eval("ISNUMBER(A1)"), Ok(0.));
    assert_eq!(eval("ISNUMBER(A2)"), Ok(1.));
    assert!(eval("ISNUMBER(A2:A3)").is_err());
    assert!(eval("ISNUMBER(4)").is_err());
    assert!(Parser::parse("ISNUMBER(A2)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("COUNTIF(A1:A3,4)"), Ok(1.));
    assert_eq!(eval("COUNTIF(A2:A3 ,4)"), Ok(1.));
    assert_eq!(eval("SUMIF(A2:A3,4,A1:A2 )"), Ok(-2.5));
    assert_eq!(eval(r#"COUNTIF(A2:A3,">=1e-999")"#), Err(Error::Number));
    assert_eq!(eval(r#"COUNTIF(A2:A3,"<=-1e-999")"#), Err(Error::Number));
    assert_eq!(eval(r#"COUNTIF(A2:A3,"=0e-999")"#), Ok(0.));
    assert_eq!(eval(r#"COUNTIF(A1:A3,">=4")"#), Ok(1.));
    assert_eq!(eval(r#"COUNTIF(A1:A3,"<>0")"#), Ok(2.));
    assert_eq!(eval(r#"SUMIF(A2:A3,"<-.25")"#), Ok(-2.5));
    assert_eq!(eval(r#"AVERAGEIF(A2:A3,">=4e0")"#), Ok(4.));
    for malformed in [r#"COUNTIF(A2:A3,">")"#, r#"COUNTIF(A2:A3,">=1x")"#,
        r#"COUNTIF(A2:A3,"*")"#, r#"COUNTIF(A2:A3,">= 1")"#] {
        assert!(eval(malformed).is_err());
    }
    assert_eq!(eval(r#"COUNTIF(A2:A3,">1e999")"#), Err(Error::Number));
    let oversized = format!("COUNTIF(A2:A3,\">{}\")", "1".repeat(MAX_EXPRESSION));
    assert_eq!(eval(&oversized), Err(Error::Limit));
    assert!(Parser::parse(r#"COUNTIF(A2:A3,">=4")"#, Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("SUMIF(A2:A3,4)"), Ok(4.));
    assert_eq!(eval("SUMIF(A2:A3,4,A1:A2)"), Ok(-2.5));
    assert_eq!(eval("AVERAGEIF(A2:A3,-2.5,A2:A3)"), Ok(-2.5));
    assert_eq!(eval("AVERAGEIF(A2:A3,7)"), Err(Error::DivideByZero));
    assert_eq!(eval("SUMIF(A2:A3,4,A2)"), Err(Error::Value));
    assert!(Parser::parse("COUNTIF(A2:A3,4)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("SUMPRODUCT(A2:A3,A2:A3)"), Ok(22.25));
    assert_eq!(eval("SUMPRODUCT(A1:A3,A1:A3)"), Ok(22.25));
    assert_eq!(eval("SUMPRODUCT(A2:A3,A2)"), Err(Error::Value));
    assert!(Parser::parse("SUMPRODUCT(A2:A3)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("MEDIAN(1,9,3)"), Ok(3.));
    assert_eq!(eval("MEDIAN(1,9,3,5)"), Ok(4.));
    assert_eq!(eval("MEDIAN(A1)"), Err(Error::Number));
    assert!(Parser::parse("MEDIAN(1,2)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("EVEN(0)"), Ok(0.));
    assert_eq!(eval("EVEN(2.1)"), Ok(4.));
    assert_eq!(eval("EVEN(-2.1)"), Ok(-4.));
    assert_eq!(eval("ODD(0)"), Ok(1.));
    assert_eq!(eval("ODD(-2)"), Ok(-3.));
    assert_eq!(eval("ODD(9007199254740991)"), Ok(9007199254740991.));
    assert_eq!(eval("ODD(9007199254740992)"), Err(Error::Number));
    assert_eq!(eval("IFERROR(ODD(9007199254740992),7)"), Ok(7.));
    assert_eq!(eval("EVEN(A1)"), Err(Error::Value));
    for function in ["EVEN(2.1)", "ODD(2.1)"] {
        assert!(Parser::parse(function, Cell { row: 2, column: 0 }, false).is_err());
        assert!(Parser::scoped_mode(function, Region { base: 0, last: Cell { row: 2, column: 0 } },
            None, false, FormulaMode::EditedWorkbook).is_ok());
    }
    assert_eq!(eval("EXP(0)"), Ok(1.));
    assert_eq!(eval("LN(1)"), Ok(0.));
    assert_eq!(eval("LOG10(100)"), Ok(2.));
    assert_eq!(eval("LN(0)"), Err(Error::Number));
    assert_eq!(eval("LOG10(-1)"), Err(Error::Number));
    assert_eq!(eval("EXP(1000)"), Err(Error::Number));
    assert!(Parser::parse("EXP(1)", Cell { row: 2, column: 0 }, false).is_err());
    assert!(Parser::parse("LN(1)", Cell { row: 2, column: 0 }, false).is_err());
    assert!(Parser::parse("LOG10(1)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("POWER(2,3)"), Ok(8.));
    assert_eq!(eval("POWER(0,-1)"), Err(Error::DivideByZero));
    assert_eq!(eval("POWER(0,-1)"), eval("0^-1"));
    assert_eq!(eval("MEDIAN(5e-324,5e-324)"), Ok(5e-324));
    assert_eq!(eval("MEDIAN(5e-324,1e-323)"), Ok(1e-323));
    assert_eq!(eval("MEDIAN(-5e-324,1e-323)"), Ok(0.));
    assert_eq!(eval("IFERROR(MEDIAN(5e-324,1e-323),7)"), Ok(1e-323));
    assert_eq!(eval("MEDIAN(-1e308,1e308)"), Ok(0.));
    assert_eq!(eval("POWER(-2,0.5)"), Err(Error::Number));
    assert_eq!(eval("TRUNC(-12.99)"), Ok(-12.));
    assert_eq!(eval("TRUNC(-125,-1)"), Ok(-120.));
    assert!(eval("POWER(2)").is_err());
    assert!(eval("TRUNC(1,2,3)").is_err());
    assert!(Parser::parse("POWER(2,3)", Cell { row: 2, column: 0 }, false).is_err());
    assert_eq!(eval("QUOTIENT(7,3)"), Ok(2.));
    assert_eq!(eval("QUOTIENT(-7,3)"), Ok(-2.));
    assert_eq!(eval("QUOTIENT(7,-3)"), Ok(-2.));
    assert_eq!(eval("QUOTIENT(A2,A3)"), Ok(0.));
    assert_eq!(eval("QUOTIENT(A1,3)"), Err(Error::Value));
    assert_eq!(eval("QUOTIENT(7,0)"), Err(Error::DivideByZero));
    assert_eq!(eval("IFERROR(QUOTIENT(7,0),4)"), Ok(4.));
    assert!(eval("QUOTIENT(7)").is_err());
    assert!(eval("QUOTIENT(7,3,2)").is_err());
    assert!(Parser::parse("QUOTIENT(7,3)", Cell { row: 2, column: 0 }, false).is_ok());
    assert_eq!(eval("MOD(-7,3)"), Ok(2.));
    assert_eq!(eval("MOD(7,-3)"), Ok(-2.));
    assert_eq!(eval("MOD(7,0)"), Err(Error::DivideByZero));
    assert_eq!(eval("SQRT(A2)"), Err(Error::Number));
    assert_eq!(eval("ABS(A1)"), Err(Error::Value));
    assert!(eval("ROUND(A2)").is_err());
    assert!(eval("ABS(A2:A3)").is_err());
    assert!(eval("SIGN(A2,A3)").is_err());
    assert!(eval("CUSTOM(A2)").is_err());
    let shared = SharedFormula::read("ROUND(ABS(A2),$A$3)", Cell { row: 1, column: 1 }).unwrap();
    assert_eq!(shared.shifted(Cell { row: 2, column: 1 }).as_deref(), Some("ROUND(ABS(A3),$A$3)"));
}

#[cfg(test)]
#[test]
fn conditional_aggregates_keep_compensation_across_dependencies() {
    let last = Cell { row: 3, column: 0 };
    let mut slots = [
        Slot::Plain(Scalar::Text),
        Slot::Plain(Scalar::Number(1e16)),
        Slot::Waiting,
        Slot::Plain(Scalar::Number(-1e16)),
    ];
    for formula in [r#"SUMIF(A2:A4,"<>0")"#, r#"SUMIFS(A2:A4,A2:A4,"<>0")"#] {
        let code = Parser::parse(formula, last, true).unwrap();
        let mut frame = Frame::new(4, code, false);
        let mut budget = MAX_TOTAL_STEPS;
        slots[2] = Slot::Waiting;
        assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(2))));
        slots[2] = Slot::Done(Ok(1.));
        assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Complete(n)) if n == 1.));
    }
    slots[1] = Slot::Plain(Scalar::Number(1e308));
    slots[2] = Slot::Plain(Scalar::Number(1e308));
    for formula in [r#"AVERAGEIF(A2:A3,">0")"#, r#"AVERAGEIFS(A2:A3,A2:A3,">0")"#] {
        let code = Parser::parse(formula, last, true).unwrap();
        let mut budget = MAX_TOTAL_STEPS;
        assert!(matches!(Frame::new(4, code, false).advance(&slots, &mut budget),
            Ok(Progress::Complete(n)) if n == 1e308));
    }
}

#[cfg(test)]
#[test]
fn numeric_conditionals_are_lazy_and_local_only() {
    let last = Cell { row: 5, column: 0 };
    let slots = [
        Slot::Plain(Scalar::Text),
        Slot::Plain(Scalar::Number(-2.5)),
        Slot::Plain(Scalar::Number(4.)),
        Slot::Waiting,
        Slot::Active,
        Slot::Plain(Scalar::Blank),
    ];
    let eval = |input: &str| -> Result<f64> {
        let code = Parser::parse(input, last, true)?;
        let mut budget = MAX_TOTAL_STEPS;
        match Frame::new(6, code, false).advance(&slots, &mut budget)? {
            Progress::Complete(n) => Ok(n),
            Progress::Need(_) => panic!("unselected branch followed a dependency"),
        }
    };
    assert_eq!(eval("ISNUMBER(A6)"), Ok(0.));
    assert_eq!(eval("IF(0,ISNUMBER(A4),7)"), Ok(7.));
    assert_eq!(eval("IFERROR(ISNUMBER(A5),7)"), Err(Error::Cycle));
    let code = Parser::parse("ISNUMBER(A4)", last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(3))));
    let mut resolved = slots;
    resolved[3] = Slot::Done(Ok(4.));
    assert!(matches!(frame.advance(&resolved, &mut budget), Ok(Progress::Complete(1.))));
    assert_eq!(eval("IF(0,SUMSQ(A4),7)"), Ok(7.));
    assert_eq!(eval("IFERROR(SUMSQ(1e200),7)"), Ok(7.));
    let code = Parser::parse("SUMSQ(A2:A4)", last, true).unwrap();
    let mut sumsq = Frame::new(6, code, false);
    let mut steps = MAX_TOTAL_STEPS;
    assert!(matches!(sumsq.advance(&slots, &mut steps), Ok(Progress::Need(3))));
    let mut resolved = slots;
    resolved[3] = Slot::Done(Ok(3.));
    assert!(matches!(sumsq.advance(&resolved, &mut steps), Ok(Progress::Complete(31.25))));
    assert_eq!(eval("IFERROR(LARGE(A2:A3,0),7)"), Ok(7.));
    assert_eq!(eval("IF(0,SMALL(A4:A5,1),6)"), Ok(6.));
    // A mismatched earlier criterion skips even a cyclic later range.
    assert_eq!(eval("COUNTIFS(A2,4,A5,1)"), Ok(0.));
    // Suspension while reading the second criterion preserves prior progress.
    let code = Parser::parse(r#"COUNTIFS(A2:A3,">0",A3:A4,">0")"#, last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(3))));
    let after_suspension = budget;
    let mut resolved = slots;
    resolved[3] = Slot::Done(Ok(9.));
    assert!(matches!(frame.advance(&resolved, &mut budget), Ok(Progress::Complete(1.))));
    assert!(budget < after_suspension);
    // A matched value range can suspend after earlier rows and criteria.
    let code = Parser::parse(r#"SUMIFS(A3:A4,A2:A3,">0",A2:A3,"<=4")"#, last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(3))));
    assert!(matches!(frame.advance(&resolved, &mut budget), Ok(Progress::Complete(9.))));
    // A dependent error resumes into IFERROR with its aggregate state cleared.
    let code = Parser::parse(r#"IFERROR(SUMIFS(A3:A4,A2:A3,">0"),7)"#, last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(3))));
    resolved[3] = Slot::Done(Err(Error::Number));
    assert!(matches!(frame.advance(&resolved, &mut budget), Ok(Progress::Complete(7.))));
    let code = Parser::parse("IFERROR(COUNTIFS(A2:A3,1),7)", last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Limit)));
    assert_eq!(eval("IFERROR(AVERAGEIFS(A2:A3,A2:A3,7),8)"), Ok(8.));
    assert_eq!(eval("IF(0,COUNTIFS(A4:A5,1),6)"), Ok(6.));
    assert_eq!(eval("IFERROR(COUNTIFS(A5,1),7)"), Err(Error::Cycle));
    assert_eq!(eval("IFERROR(AVERAGEIF(A2:A3,7),8)"), Ok(8.));
    assert_eq!(eval("IF(0,COUNTIF(A4:A5,1),6)"), Ok(6.));
    assert_eq!(eval("IFERROR(SUMPRODUCT(A2:A3,A2),7)"), Ok(7.));
    assert_eq!(eval("IF(0,SUMPRODUCT(A4:A5,A4:A5),6)"), Ok(6.));
    assert_eq!(eval("IFERROR(MEDIAN(A6),7)"), Ok(7.));
    assert_eq!(eval("IF(0,MEDIAN(A4:A5),6)"), Ok(6.));
    assert_eq!(eval("MEDIAN(1,IFERROR(MEDIAN(1,1/0),3),5)"), Ok(3.));
    assert_eq!(eval("IFERROR(1/0,7)"), Ok(7.));
    assert_eq!(eval("IFERROR(3,1/0)"), Ok(3.));
    assert_eq!(eval("IFERROR(SUM(2,SQRT(-1)),9)"), Ok(9.));
    assert_eq!(eval("SUM(2,IFERROR(SUM(3,1/0),4))"), Ok(6.));
    assert_eq!(eval("IFERROR(IFERROR(1/0,1/0),8)"), Ok(8.));
    assert_eq!(eval("IFERROR(A5,8)"), Err(Error::Cycle));
    let code = Parser::parse("SUMIF(A2:A3,4,A3:A4)", last, true).unwrap();
    let mut suspended = Frame::new(6, code, false);
    let mut steps = MAX_TOTAL_STEPS;
    assert!(matches!(suspended.advance(&slots, &mut steps), Ok(Progress::Need(3))));
    let mut resolved = slots;
    resolved[3] = Slot::Done(Ok(9.));
    assert!(matches!(suspended.advance(&resolved, &mut steps), Ok(Progress::Complete(9.))));
    assert_eq!(eval("IFERROR(COUNTIF(A5,1),7)"), Err(Error::Cycle));
    let code = Parser::parse("SUM(2,IFERROR(SUM(3,A4),7))", last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(3))));
    let mut resolved = slots;
    resolved[3] = Slot::Done(Err(Error::DivideByZero));
    assert!(matches!(frame.advance(&resolved, &mut budget), Ok(Progress::Complete(9.))));
    let mut frame = Frame::new(6, Parser::parse("IFERROR(1/0,7)", last, true).unwrap(), false);
    let mut exhausted = 1;
    assert!(matches!(frame.advance(&slots, &mut exhausted), Err(Error::Limit)));

    assert!(Parser::parse("IFERROR(1,2)", last, false).is_err());
    assert!(eval("IFERROR(1)").is_err());
    assert_eq!(eval("IF(A2>0,A2*A3,0)"), Ok(0.));
    assert_eq!(eval("IF(A3>=4, A3*2+1, 1/0)"), Ok(9.));
    assert_eq!(eval("IF(A3<>4,1/0,IF(A2<0,7,8))"), Ok(7.));
    assert_eq!(eval("IF(0,A4,A3)"), Ok(4.));
    assert_eq!(eval("IF(1,A3,A5)"), Ok(4.));
    assert_eq!(eval("IF(-2,SUM(A2:A3),A5)"), Ok(1.5));
    assert_eq!(eval("IF(1,A5,A3)"), Err(Error::Cycle));
    assert_eq!(eval("IF(0,A3,1/0)"), Err(Error::DivideByZero));
    assert_eq!(eval("IF(A1,1,0)"), Err(Error::Value));
    assert_eq!(eval("SUM(IF(1,A1,5))"), Err(Error::Value));
    assert_eq!(eval("IF(1,A6,2)"), Ok(0.));
    assert_eq!(eval("A3+2=6"), Ok(1.));
    assert_eq!(eval("A2<=-2"), Ok(1.));
    assert_eq!(eval("A2>=-2"), Ok(0.));
    assert_eq!(eval("(A3>0)+2"), Ok(3.));
    assert_eq!(eval("1<2<3"), Err(Error::Syntax));
    assert_eq!(eval("IF(1,2)"), Err(Error::Syntax));
    assert_eq!(eval("IF(1,2,CUSTOM(A3))"), Err(Error::Name));
    assert_eq!(eval("IF(1,2,A8)"), Err(Error::Reference));
    assert_eq!(eval("IF(1,2,A0)"), Err(Error::Reference));
    assert_eq!(eval("IF(1,2,SUM(A2:A8))"), Err(Error::Reference));
    assert_eq!(eval("IF(1,2,[Other]Sheet!A2)"), Err(Error::Reference));
    assert_eq!(eval("IF(1,2,A1)"), Ok(2.));
    let names = Names::new();
    assert!(matches!(Parser::scoped("IF(1,2,'Missing Sheet'!A2)", Region { base: 0, last }, Some(&names), false, true), Err(Error::Reference)));
    assert!(Parser::parse("IF(1,2,3)", last, false).is_err());
    assert!(Parser::parse("A3>0", last, false).is_err());
    assert!(Parser::parse("SUM(A2:A3)+2", last, false).is_ok());
    let shared = SharedFormula::read("IF(A2>$B$2,A2*C2,0)", Cell { row: 1, column: 3 }).unwrap();
    assert_eq!(shared.shifted(Cell { row: 2, column: 3 }).as_deref(), Some("IF(A3>$B$2,A3*C3,0)"));
}

#[cfg(test)]
#[test]
fn countblank_distinguishes_raw_empty_cells_and_whitespace() {
    use serde_json::json;
    let table = Table { block: Arc::new(json!({"type":"table","id":"t",
        "columns":["", " "], "rows":[["", " "],["0", "=1-1"],
        ["=COUNTBLANK(A1:B3)", "=A2+1"]]})), slide: None };
    let preview = Preview::calculate(&table);
    assert_eq!(preview.result(Cell { row: 3, column: 0 }), Some(Ok(2.)));
    assert_eq!(preview.result(Cell { row: 3, column: 1 }), Some(Ok(1.)));
    let slide = Table { block: Arc::new(json!({"type":"table","id":"s",
        "columns":["Data"], "rows":[[null],["=COUNTBLANK(A2:A2)"],["=A2+1"]]})),
        slide: Some("slide".into()) };
    let preview = Preview::calculate(&slide);
    assert_eq!(preview.result(Cell { row: 2, column: 0 }), Some(Ok(1.)));
    assert_eq!(preview.result(Cell { row: 3, column: 0 }), Some(Err(Error::Value)));
    let last = Cell { row: 3, column: 0 };
    for mode in [FormulaMode::Workbook, FormulaMode::EditedWorkbook] {
        assert!(Parser::scoped_mode("COUNTBLANK(A2:A3)", Region { base: 0, last }, None, false, mode).is_err());
    }
    assert!(Parser::parse("COUNTBLANK(A2:A3,A4)", last, true).is_err());
    let mut slots = [Slot::Plain(Scalar::Text), Slot::Plain(Scalar::Empty),
        Slot::Waiting, Slot::Plain(Scalar::Blank)];
    let code = Parser::parse("COUNTBLANK(A2:A3)", last, true).unwrap();
    let mut frame = Frame::new(4, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(2))));
    slots[2] = Slot::Done(Ok(0.));
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Complete(1.))));
    slots[2] = Slot::Active;
    let code = Parser::parse("IFERROR(COUNTBLANK(A2:A3),7)", last, true).unwrap();
    let mut frame = Frame::new(4, code.clone(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Cycle)));
    let mut frame = Frame::new(4, code, false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Limit)));
}

#[cfg(test)]
#[test]
fn countblank_ignores_calculation_errors_but_not_cycles_or_limits() {
    use serde_json::json;
    let table = Table { block: Arc::new(json!({"type":"table", "id":"t", "columns":["A","B"],
        "rows":[["=1/0", ""], ["", " "], ["=COUNTBLANK(A2:B3)", "=IFERROR(COUNTBLANK(A2:B3),9)"]]})), slide: None };
    let preview = Preview::calculate(&table);
    assert_eq!(preview.result(Cell { row: 1, column: 0 }), Some(Err(Error::DivideByZero)));
    assert_eq!(preview.result(Cell { row: 3, column: 0 }), Some(Ok(2.)));
    assert_eq!(preview.result(Cell { row: 3, column: 1 }), Some(Ok(2.)));
    let last = Cell { row: 2, column: 0 };
    let code = Parser::parse("IFERROR(COUNTBLANK(A2:A3),7)", last, true).unwrap();
    for error in [Error::Cycle, Error::Limit, Error::Syntax, Error::Name, Error::Reference] {
        let slots = [Slot::Plain(Scalar::Text), Slot::Plain(Scalar::Empty), Slot::Done(Err(error))];
        let formula = if matches!(error, Error::Cycle | Error::Limit) { code.clone() }
            else { Parser::parse("COUNTBLANK(A2:A3)", last, true).unwrap() };
        let mut frame = Frame::new(3, formula, false);
        let mut budget = MAX_TOTAL_STEPS;
        assert!(matches!(frame.advance(&slots, &mut budget), Err(found) if found == error));
    }
}

#[cfg(test)]
#[test]
fn geometric_mean_resumes_ranges_and_preserves_domain_and_budget_errors() {
    let last = Cell { row: 3, column: 0 };
    let mut slots = [Slot::Plain(Scalar::Text), Slot::Plain(Scalar::Number(2.)),
        Slot::Waiting, Slot::Plain(Scalar::Blank)];
    let code = Parser::parse("GEOMEAN(A1:A4)", last, true).unwrap();
    let mut single = Frame::new(4, Parser::parse("geomean(2.5)", last, true).unwrap(), false);
    let mut single_budget = MAX_TOTAL_STEPS;
    assert!(matches!(single.advance(&slots, &mut single_budget), Ok(Progress::Complete(2.5))));
    let mut frame = Frame::new(4, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(2))));
    slots[2] = Slot::Done(Ok(8.));
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Complete(n)) if (n - 4.).abs() < 1e-12));
    for (formula, expected) in [("GEOMEAN(0)", Error::Number), ("GEOMEAN(-2)", Error::Number),
        ("GEOMEAN(A1)", Error::Number)] {
        let mut frame = Frame::new(4, Parser::parse(formula, last, true).unwrap(), false);
        let mut budget = MAX_TOTAL_STEPS;
        assert!(matches!(frame.advance(&slots, &mut budget), Err(e) if e == expected));
    }
    let mut frame = Frame::new(4, Parser::parse("IFERROR(GEOMEAN(0),7)", last, true).unwrap(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Complete(7.))));
    let code = Parser::parse("IFERROR(GEOMEAN(A2:A3),7)", last, true).unwrap();
    slots[2] = Slot::Active;
    let mut frame = Frame::new(4, code.clone(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Cycle)));
    let mut frame = Frame::new(4, code, false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Limit)));
    for mode in [FormulaMode::Workbook, FormulaMode::EditedWorkbook] {
        assert!(Parser::scoped_mode("GEOMEAN(A2:A3)", Region { base: 0, last }, None, false, mode).is_err());
    }
}

#[cfg(test)]
#[test]
fn sumproduct_resumes_dependencies_and_preserves_uncatchable_errors() {
    let last = Cell { row: 2, column: 1 };
    let mut slots = [Slot::Plain(Scalar::Text), Slot::Plain(Scalar::Text),
        Slot::Plain(Scalar::Number(2.)), Slot::Plain(Scalar::Number(4.)),
        Slot::Plain(Scalar::Number(3.)), Slot::Waiting];
    let code = Parser::parse("SUMPRODUCT(A2:A3,B2:B3)", last, true).unwrap();
    let mut frame = Frame::new(6, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Need(5))));
    slots[5] = Slot::Done(Ok(5.));
    assert!(matches!(frame.advance(&slots, &mut budget), Ok(Progress::Complete(23.))));

    let code = Parser::parse("IFERROR(SUMPRODUCT(A2:A3,B2:B3),7)", last, true).unwrap();
    slots[5] = Slot::Active;
    let mut frame = Frame::new(6, code.clone(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Cycle)));
    let mut frame = Frame::new(6, code, false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&slots, &mut budget), Err(Error::Limit)));
    assert!(Parser::parse("SUMPRODUCT(A2:A3,B2:B3)", last, false).is_err());
}

#[cfg(test)]
#[test]
fn conditional_parser_limits_include_unselected_branches() {
    let last = Cell { row: 5, column: 0 };
    let deep = format!("{}1{}", "IF(1,0,".repeat(MAX_NESTING), ")".repeat(MAX_NESTING));
    let wide = format!("IF(1,0,SUM({}))", vec!["1"; MAX_CODE].join(","));
    let long = format!("IF(1,0,{}1)", " ".repeat(MAX_EXPRESSION));
    for input in [deep, wide, long] {
        assert!(matches!(Parser::parse(&input, last, true), Err(Error::Limit)));
    }
}

#[cfg(test)]
#[test]
fn both_workbook_exports_reject_subnormal_intermediates() {
    let table = serde_json::json!({"type":"table", "columns":["Result"], "rows":[
        ["=1e-320*1e308"], ["=1e-200*1e-110*1e200"],
        ["=PRODUCT(1e-200,1e-110,1e200)"], ["=1e-307%*1e200"],
        ["=A2+1"], ["=ABS(4)+2"]
    ]});
    let entries = [(None, &table)];
    let old = Preview::for_workbook_export(&entries, |_, _, _| true).unwrap();
    let edited = Preview::for_edited_workbook_export(&entries, |_, _, _| true).unwrap();
    for row in 1..=5 {
        let cell = Cell { row, column: 0 };
        assert_eq!(old[0].result(cell), Some(Err(Error::Number)));
        assert_eq!(edited[0].result(cell), Some(Err(Error::Number)));
    }
    let last = Cell { row: 6, column: 0 };
    assert_eq!(old[0].result(last), Some(Ok(6.)));
    assert_eq!(edited[0].result(last), Some(Ok(6.)));
    let named = [(Some("Review".into()), &table)];
    assert!(Preview::for_edited_workbook_export(&named, |_, _, _| true).is_none());
}

#[cfg(test)]
#[test]
fn shared_formula_preserves_mixed_addresses_when_filling() {
    let stats = SharedFormula::read("STDEV.S($A2:B$4)", Cell { row: 1, column: 1 }).unwrap();
    assert_eq!(stats.shifted(Cell { row: 2, column: 2 }).as_deref(), Some("STDEV.S($A3:C$4)"));
    let source = "$a02 + B$003 + $c$04 + d05";
    let master = SharedFormula::read(source, Cell { row: 1, column: 1 }).unwrap();
    assert_eq!(
        master.shifted(Cell { row: 3, column: 2 }).as_deref(),
        Some("$a04 + C$003 + $c$04 + e07")
    );
    assert_eq!(master.shifted(Cell { row: 1, column: 1 }).as_deref(), Some(source));
    let first = SharedFormula::read("A1", Cell { row: 1, column: 1 }).unwrap();
    assert!(first.shifted(Cell { row: 0, column: 0 }).is_none());
}

/// A parsed worksheet master, never a result or an instruction to execute.
pub(super) struct FillScope(Names);

impl FillScope {
    pub(super) fn new(active: &Table, sheets: &super::workbook::Sheets) -> Self {
        Self(Book::new(active, Some(sheets)).names)
    }
}

/// Translate only tokens accepted by the same local grammar as Preview.
pub struct SharedFormula {
    source: String,
    anchor: Cell,
    last: Cell,
    references: Vec<Reference>,
}

impl SharedFormula {
    const LAST: Cell = Cell { row: 2000, column: 29 };

    pub fn read(source: &str, anchor: Cell) -> Option<Self> {
        Self::in_table(source, anchor, Self::LAST).ok()
    }

    // A grid fill uses the actual saved table bounds. The worksheet importer
    // only knows the import limits when it resolves a shared formula master.
    pub(super) fn in_table(source: &str, anchor: Cell, last: Cell) -> Result<Self> {
        Self::in_scope(source, anchor, last, None)
    }

    pub(super) fn in_scope(source: &str, anchor: Cell, last: Cell, scope: Option<&FillScope>) -> Result<Self> {
        if source.len() > MAX_EXPRESSION { return Err(Error::Limit); }
        if anchor.row > last.row || anchor.column > last.column { return Err(Error::Reference); }
        Self::scoped_structure(source, anchor, last, scope, true)
    }

    pub(super) fn scoped_structure(source: &str, anchor: Cell, last: Cell, scope: Option<&FillScope>, active: bool) -> Result<Self> {
        if source.len() > MAX_EXPRESSION { return Err(Error::Limit); }
        // Only base zero denotes the edited sheet. A nonzero default keeps
        // unqualified sibling references local while parsing their ranges.
        let region = Region { base: if active { 0 } else { usize::MAX }, last };
        let parsed = Parser::scoped(source, region, scope.map(|s| &s.0), true, true)?;
        Ok(Self {
            source: source.to_owned(), anchor, last,
            references: parsed.references.ok_or(Error::Syntax)?,
        })
    }

    pub fn shifted(&self, target: Cell) -> Option<String> {
        if target.row > self.last.row || target.column > self.last.column { return None; }
        self.rewrite(|_, part| {
            let mut cell = part.cell;
            if !part.column_fixed {
                cell.column = cell.column.checked_add(target.column)?.checked_sub(self.anchor.column)?;
            }
            if !part.row_fixed {
                cell.row = cell.row.checked_add(target.row)?.checked_sub(self.anchor.row)?;
            }
            if cell.column > part.last.column || cell.row > part.last.row { return None; }
            Some(cell)
        })
    }

    pub(super) fn restructured(&self, axis: super::structure::Axis) -> Option<String> {
        let mut endpoint = None;
        self.rewrite(|index, part| {
            if let Some(end) = endpoint.take() { return Some(end); }
            if !part.tracks_active { return Some(part.cell); }
            if let Some(next) = self.references.get(index + 1) {
                if self.source.get(part.end..next.start)?.trim_start().starts_with(':') {
                    let (a, b) = axis.range(part.cell, next.cell)?;
                    endpoint = Some(b);
                    return Some(a);
                }
            }
            axis.point(part.cell)
        })
    }

    fn rewrite(&self, mut map: impl FnMut(usize, &Reference) -> Option<Cell>) -> Option<String> {
        let mut out = String::with_capacity(self.source.len());
        let mut offset = 0;
        for (index, part) in self.references.iter().enumerate() {
            out.push_str(self.source.get(offset..part.start)?);
            let cell = map(index, part)?;
            // Keep locked and unmoved components verbatim. A vertical fill of
            // =$a2+$b$003 must not rewrite the literal spelling of either column.
            let original = self.source.get(part.start..part.end)?;
            offset = part.end;
            if cell == part.cell {
                out.push_str(original);
                continue;
            }
            let (prefix, digits) = original.split_at(original.find(|c: char| c.is_ascii_digit())?);
            let letters = prefix.trim_matches('$');
            let address = cell.address();
            let (column, row) = address.split_at(address.find(|c: char| c.is_ascii_digit())?);
            if part.column_fixed { out.push('$'); }
            if cell.column == part.cell.column {
                out.push_str(letters);
            } else if letters.bytes().all(|b| b.is_ascii_lowercase()) {
                out.push_str(&column.to_ascii_lowercase());
            } else {
                out.push_str(column);
            }
            if part.row_fixed { out.push('$'); }
            if cell.row == part.cell.row {
                out.push_str(digits);
            } else {
                if digits.starts_with('0') {
                    out.extend(std::iter::repeat_n('0', digits.len().saturating_sub(row.len())));
                }
                out.push_str(row);
            }
        }
        out.push_str(self.source.get(offset..)?);
        (out.len() <= MAX_EXPRESSION).then_some(out)
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Plain(Scalar),
    Unrepresentable,
    Waiting,
    Active,
    Done(Result<f64>),
}

struct CatchPoint { target: usize, values: usize, aggregates: usize }

struct MultiState { criteria: Vec<f64>, index: usize, sum: StableSum, count: usize }

struct Frame {
    index: usize,
    code: Vec<Op>,
    pc: usize,
    cursor: Option<Cell>,
    conditional: Option<(StableSum, usize)>,
    multi: Option<MultiState>,
    values: Vec<Scalar>,
    aggregates: Vec<Aggregate>,
    catches: Vec<CatchPoint>,
    steps: usize,
    strict_numeric: bool,
    portable_numeric: bool,
}

enum Progress {
    Need(usize),
    Complete(f64),
}

impl Frame {
    fn new(index: usize, code: Vec<Op>, strict_numeric: bool) -> Self {
        Self {
            index, code, pc: 0, cursor: None, conditional: None, multi: None, values: Vec::new(),
            aggregates: Vec::new(), catches: Vec::new(), steps: MAX_CELL_STEPS, strict_numeric, portable_numeric: false,
        }
    }

    fn push(&mut self, value: Scalar) -> Result<()> {
        // Excel does not represent subnormal numbers. The separate edited
        // workbook export rejects intermediate and literal subnormals too,
        // even if a later operation would produce a normal cached result.
        if self.strict_numeric && matches!(value, Scalar::Number(n) if n.is_subnormal()) {
            return Err(Error::Number);
        }
        self.values.push(value);
        Ok(())
    }

    fn pop(&mut self) -> Result<Scalar> {
        self.values.pop().ok_or(Error::Syntax)
    }

    fn binary(&mut self, op: u8) -> Result<()> {
        let right = self.pop()?.numeric()?;
        let left = self.pop()?.numeric()?;
        let n = match op {
            b'+' => left + right,
            b'-' => left - right,
            b'*' => left * right,
            b'/' if right == 0.0 => return Err(Error::DivideByZero),
            b'/' => left / right,
            b'^' if left == 0.0 && right < 0.0 => return Err(Error::DivideByZero),
            b'^' => left.powf(right),
            _ => return Err(Error::Syntax),
        };
        self.push(Scalar::Number(finite(n)?))?;
        Ok(())
    }

    fn advance(&mut self, slots: &[Slot], remaining: &mut usize) -> Result<Progress> {
        while let Some(&op) = self.code.get(self.pc) {
            if self.steps == 0 || *remaining == 0 { return Err(Error::Limit); }
            self.steps -= 1;
            *remaining -= 1;
            let result = (|| -> Result<Option<Progress>> {
            match op {
                Op::Catch(target) => self.catches.push(CatchPoint { target, values: self.values.len(), aggregates: self.aggregates.len() }),
                Op::EndCatch => { self.catches.pop().ok_or(Error::Syntax)?; }
                Op::Literal(value) => self.push(Scalar::Number(value))?,
                Op::Negate | Op::Percent => {
                    let n = self.pop()?.numeric()?;
                    let value = if matches!(op, Op::Negate) { -n } else { n / 100.0 };
                    self.push(Scalar::Number(value))?;
                }
                Op::Binary(operator) => self.binary(operator)?,
                Op::Compare(comparison) => {
                    let right = self.pop()?.numeric()?;
                    let left = self.pop()?.numeric()?;
                    self.push(Scalar::Number(comparison.apply(left, right)))?;
                }
                Op::JumpIfFalse(target) => {
                    if self.pop()?.numeric()? == 0.0 {
                        self.pc = target;
                        return Ok(None);
                    }
                }
                Op::Jump(target) => {
                    self.pc = target;
                    return Ok(None);
                }
                Op::RequireNumber => {
                    let value = self.pop()?.numeric()?;
                    self.push(Scalar::Number(value))?;
                }
                Op::IsNumber => {
                    let value = self.pop()?;
                    self.push(Scalar::Number(if matches!(value, Scalar::Number(_)) { 1. } else { 0. }))?;
                }
                Op::Numeric(function) => {
                    let rhs = if function.binary() { self.pop()?.numeric()? } else { 0. };
                    let value = function.apply(self.pop()?.numeric()?, rhs)?;
                    self.push(Scalar::Number(value))?;
                }
                Op::Start(function) => {
                    self.aggregates.push(Aggregate { function, count: 0, value: 0.0, stable: StableSum::default(), stable_used: false, numbers: Vec::new(), shape: None, position: 0 });
                }
                Op::AddArgument => {
                    let value = self.pop()?;
                    self.aggregates.last_mut().ok_or(Error::Syntax)?.add(value, self.strict_numeric, self.portable_numeric)?;
                }
                Op::FinishRank => {
                    let rank = self.pop()?.numeric()?.trunc();
                    let mut aggregate = self.aggregates.pop().ok_or(Error::Syntax)?;
                    if rank < 1. || rank > aggregate.numbers.len() as f64 { return Err(Error::Number); }
                    aggregate.numbers.sort_unstable_by(f64::total_cmp);
                    let rank = rank as usize;
                    let index = if matches!(aggregate.function, Function::Large) { aggregate.numbers.len() - rank } else { rank - 1 };
                    self.push(Scalar::Number(aggregate.numbers[index]))?;
                }
                Op::Finish => {
                    let value = self.aggregates.pop().ok_or(Error::Syntax)?.finish(self.portable_numeric)?;
                    self.push(Scalar::Number(value))?;
                }
                Op::Lookup(kind, region, range) => return self.lookup_step(kind, region, range, slots),
                Op::XLookup(plan) => return self.xlookup_step(plan, slots),
                Op::MultiRange(..) => return Err(Error::Syntax),
                Op::MultiStart(kind, region, range, length) => {
                    if self.multi.is_none() {
                        let mut criteria = Vec::with_capacity(length);
                        for _ in 0..length { criteria.push(self.pop()?.numeric()?); }
                        criteria.reverse();
                        self.multi = Some(MultiState { criteria, index: 0, sum: StableSum::default(), count: 0 });
                    }
                    let cell = self.cursor.unwrap_or(range.start);
                    let index = self.multi.as_ref().ok_or(Error::Syntax)?.index;
                    let read = |region: Region, cell: Cell| -> Result<std::result::Result<Scalar, usize>> {
                        let slot = region.base + cell.row * (region.last.column + 1) + cell.column;
                        Ok(match *slots.get(slot).ok_or(Error::Reference)? {
                            Slot::Waiting => Err(slot), Slot::Active => return Err(Error::Cycle),
                            Slot::Unrepresentable => return Err(Error::Value), Slot::Plain(v) => Ok(v),
                            Slot::Done(result) => Ok(Scalar::Number(result?)),
                        })
                    };
                    let mut matched = true;
                    if index < length {
                        let Op::MultiRange(other, test, comparison) = *self.code.get(self.pc + 1 + index).ok_or(Error::Syntax)? else { return Err(Error::Syntax) };
                        let at = Cell { row: test.start.row + cell.row - range.start.row, column: test.start.column + cell.column - range.start.column };
                        let value = match read(other, at)? { Ok(v) => v, Err(slot) => return Ok(Some(Progress::Need(slot))) };
                        matched = matches!(value, Scalar::Number(n) if comparison.apply(n, self.multi.as_ref().unwrap().criteria[index]) != 0.);
                        if matched {
                            self.multi.as_mut().unwrap().index += 1;
                            return Ok(None);
                        }
                    } else {
                        let selected = if matches!(kind, ConditionalAggregate::Count) { Scalar::Blank } else {
                            match read(region, cell)? { Ok(v) => v, Err(slot) => return Ok(Some(Progress::Need(slot))) }
                        };
                        let state = self.multi.as_mut().unwrap();
                        if matches!(kind, ConditionalAggregate::Count) { state.count += 1; }
                        else if let Scalar::Number(n) = selected { state.sum.add(n)?; state.count += 1; }
                    }
                    let _ = matched;
                    self.multi.as_mut().unwrap().index = 0;
                    self.cursor = if cell.column < range.end.column { Some(Cell { column: cell.column + 1, ..cell }) }
                        else if cell.row < range.end.row { Some(Cell { column: range.start.column, row: cell.row + 1 }) } else { None };
                    if self.cursor.is_some() { return Ok(None); }
                    let state = self.multi.take().ok_or(Error::Syntax)?;
                    let value = match kind { ConditionalAggregate::Count => state.count as f64,
                        ConditionalAggregate::Sum => state.sum.result(1)?,
                        ConditionalAggregate::Average if state.count == 0 => return Err(Error::DivideByZero),
                        ConditionalAggregate::Average => state.sum.result(state.count)?, };
                    self.push(Scalar::Number(value))?;
                    self.pc += length;
                }
                Op::ConditionalAggregate(kind, comparison, region, range, other, values) => {
                    let criterion = self.values.last().copied().ok_or(Error::Syntax)?.numeric()?;
                    let cell = self.cursor.unwrap_or(range.start);
                    let target = Cell { row: values.start.row + cell.row - range.start.row,
                        column: values.start.column + cell.column - range.start.column };
                    let read = |region: Region, cell: Cell| -> Result<std::result::Result<Scalar, usize>> {
                        let index = region.base + cell.row * (region.last.column + 1) + cell.column;
                        Ok(match *slots.get(index).ok_or(Error::Reference)? {
                            Slot::Waiting => Err(index),
                            Slot::Active => return Err(Error::Cycle),
                            Slot::Unrepresentable => return Err(Error::Value),
                            Slot::Plain(value) => Ok(value),
                            Slot::Done(result) => Ok(Scalar::Number(result?)),
                        })
                    };
                    let value = match read(region, cell)? { Ok(value) => value, Err(index) => return Ok(Some(Progress::Need(index))) };
                    let matches = matches!(value, Scalar::Number(n) if comparison.apply(n, criterion) != 0.);
                    let selected = if matches && !matches!(kind, ConditionalAggregate::Count) {
                        match read(other, target)? { Ok(value) => value, Err(index) => return Ok(Some(Progress::Need(index))) }
                    } else { Scalar::Blank };
                    let (mut sum, mut count) = self.conditional.unwrap_or_default();
                    if matches {
                        if matches!(kind, ConditionalAggregate::Count) { count += 1; }
                        else if let Scalar::Number(n) = selected { sum.add(n)?; count += 1; }
                    }
                    self.cursor = if cell.column < range.end.column {
                        Some(Cell { column: cell.column + 1, ..cell })
                    } else if cell.row < range.end.row {
                        Some(Cell { column: range.start.column, row: cell.row + 1 })
                    } else { None };
                    if self.cursor.is_some() { self.conditional = Some((sum, count)); return Ok(None); }
                    self.conditional = None;
                    self.pop()?;
                    let result = match kind {
                        ConditionalAggregate::Count => count as f64,
                        ConditionalAggregate::Sum => sum.result(1)?,
                        ConditionalAggregate::Average if count == 0 => return Err(Error::DivideByZero),
                        ConditionalAggregate::Average => sum.result(count)?,
                    };
                    self.push(Scalar::Number(result))?;
                }
                Op::Read(region, first) | Op::AddRange(region, Selection { start: first, .. }) => {
                    let cell = self.cursor.unwrap_or(first);
                    let index = region.base + cell.row * (region.last.column + 1) + cell.column;
                    let value = match *slots.get(index).ok_or(Error::Reference)? {
                        Slot::Waiting => return Ok(Some(Progress::Need(index))),
                        Slot::Active => return Err(Error::Cycle),
                        Slot::Unrepresentable => return Err(Error::Value),
                        Slot::Plain(value) => value,
                        // Known calculation errors are nonblank cells. Syntax,
                        // name and reference errors may hide unsupported text
                        // results, so retain those errors; never mask cycles or limits.
                        Slot::Done(Err(error)) if matches!(op, Op::AddRange(..))
                            && matches!(error, Error::DivideByZero | Error::Number | Error::Value | Error::NotFound)
                            && self.aggregates.last().is_some_and(|a| a.function == Function::CountBlank) => Scalar::Text,
                        Slot::Done(result) => Scalar::Number(result?),
                    };
                    if let Op::AddRange(_, range) = op {
                        let aggregate = self.aggregates.last_mut().ok_or(Error::Syntax)?;
                        if matches!(aggregate.function, Function::SumProduct) {
                            let shape = (range.end.row - range.start.row + 1, range.end.column - range.start.column + 1);
                            if aggregate.shape.is_some_and(|prior| prior != shape) { return Err(Error::Value); }
                            let first_range = aggregate.shape.is_none();
                            let n = match value { Scalar::Number(n) => n, _ => 0. };
                            if first_range {
                                if aggregate.numbers.len() >= MAX_CELL_STEPS { return Err(Error::Limit); }
                                aggregate.numbers.push(n);
                            } else {
                                let product = aggregate.numbers.get_mut(aggregate.position).ok_or(Error::Syntax)?;
                                *product = finite(*product * n)?;
                            }
                            aggregate.position += 1;
                            if cell == range.end {
                                aggregate.shape = Some(shape);
                                aggregate.position = 0;
                            }
                        } else {
                            aggregate.add(value, self.strict_numeric, self.portable_numeric)?;
                        }
                        // Stream a rectangle one cell at a time. A suspended
                        // formula resumes at the exact unresolved dependency.
                        self.cursor = if cell.column < range.end.column {
                            Some(Cell { column: cell.column + 1, ..cell })
                        } else if cell.row < range.end.row {
                            Some(Cell { column: first.column, row: cell.row + 1 })
                        } else {
                            None
                        };
                        if self.cursor.is_some() { return Ok(None); }
                    } else {
                        self.push(value)?;
                    }
                }
            }
            self.pc += 1;
            Ok(None)
            })();
            match result {
                Ok(Some(progress)) => return Ok(progress),
                Ok(None) => {},
                Err(error) => {
                    // Resource and cycle failures are never masked.
                    if matches!(error, Error::Limit | Error::Cycle) { return Err(error); }
                    let Some(catch) = self.catches.pop() else { return Err(error) };
                    self.values.truncate(catch.values);
                    self.aggregates.truncate(catch.aggregates);
                    self.cursor = None;
                    self.conditional = None;
                    self.multi = None;
                    self.pc = catch.target;
                }
            }
        }
        if self.values.len() != 1 || !self.aggregates.is_empty() {
            return Err(Error::Syntax);
        }
        Ok(Progress::Complete(self.pop()?.numeric()?))
    }
}

struct Budget {
    bytes: usize,
    steps: usize,
    mode: FormulaMode,
}

impl Budget {
    fn compile(&mut self, book: &Book<'_>, index: usize) -> Result<Frame> {
        let (region, source) = book.source(index)?;
        if self.steps == 0 || source.len() > MAX_EXPRESSION || source.len() > self.bytes {
            return Err(Error::Limit);
        }
        self.bytes -= source.len();
        // Keep the existing export grammar until the conditional operators and
        // Excel's operand/result type semantics have separate parity evidence.
        let portable = self.mode != FormulaMode::Local;
        let names = if book.names.is_empty() && region.base == 0 { None } else { Some(&book.names) };
        let code = Parser::scoped_mode(source, region, names, false, self.mode)?.code;
        let mut frame = Frame::new(index, code, portable);
        frame.portable_numeric = portable;
        Ok(frame)
    }

    /// Resolve dependent formulas on an explicit stack. Active slots identify
    /// cycles, and each finished value or error is reused by later references.
    fn calculate(&mut self, book: &Book<'_>, slots: &mut [Slot], root: usize) {
        let mut stack: Vec<Frame> = Vec::new();
        let mut next = Some(root);
        loop {
            if let Some(index) = next.take() {
                if stack.len() == MAX_CHAIN {
                    // Leave uncompleted dependencies available on their own.
                    for frame in stack { slots[frame.index] = Slot::Waiting; }
                    slots[root] = Slot::Done(Err(Error::Limit));
                    return;
                }
                match self.compile(book, index) {
                    Ok(frame) => {
                        slots[index] = Slot::Active;
                        stack.push(frame);
                    }
                    Err(error) => slots[index] = Slot::Done(Err(error)),
                }
            }
            let Some(frame) = stack.last_mut() else { break };
            match frame.advance(slots, &mut self.steps) {
                Ok(Progress::Need(dependency)) => {
                    next = Some(dependency);
                    continue;
                }
                Ok(Progress::Complete(value)) if self.mode != FormulaMode::Local && value.is_subnormal() => {
                    slots[frame.index] = Slot::Done(Err(Error::Number));
                }
                Ok(Progress::Complete(value)) => slots[frame.index] = Slot::Done(Ok(value)),
                Err(error) => slots[frame.index] = Slot::Done(Err(error)),
            }
            stack.pop();
        }
    }
}

/// A preview is tied to the exact source or pending edit from which it was
/// calculated. Never serialize this cache as part of the Work revision.
pub struct Preview {
    table: Table,
    slots: Vec<Slot>,
    formulas: usize,
    errors: usize,
}

impl Preview {
    /// The saved-document exporter has no live inspector. Use exactly the same
    /// parser, bounds and local dependency checks as a reviewed table.
    pub fn for_document_table(block: &Value, compatible: impl Fn(&str) -> bool) -> Option<Self> {
        Self::for_export(block, |cell, value| cell.row == 0 || compatible(value))
    }

    pub fn for_export(block: &Value, compatible: impl Fn(Cell, &str) -> bool) -> Option<Self> {
        let table = Self::export_table(block)?;
        Some(Self::calculate_with(&table, Some(&compatible), None))
    }

    fn export_table(block: &Value) -> Option<Table> {
        let columns = block["columns"].as_array()?;
        let rows = block["rows"].as_array()?;
        if block["type"] != "table" || !(1..=30).contains(&columns.len()) || rows.len() > 2000
            || !columns.iter().all(Value::is_string)
            || rows.iter().any(|row| row.as_array().is_none_or(|cells| {
                cells.len() != columns.len() || !cells.iter().all(Value::is_string)
            }))
        {
            return None;
        }
        Some(Table { block: Arc::new(block.clone()), slide: None })
    }

    /// Evaluate all exported cells together. Only caller-verified sheet names
    /// can be reference targets. Apply each sheet's type and provenance checks
    /// even when another sheet requests its value first.
    pub fn for_workbook_export(
        entries: &[(Option<String>, &Value)],
        compatible: impl Fn(usize, Cell, &str) -> bool,
    ) -> Option<Vec<Self>> {
        Self::workbook_export(entries, compatible, FormulaMode::Workbook)
    }

    /// Edited-formula export excludes named targets. Both workbook export
    /// paths reject subnormal intermediate values, including aggregates.
    pub fn for_edited_workbook_export(
        entries: &[(Option<String>, &Value)],
        compatible: impl Fn(usize, Cell, &str) -> bool,
    ) -> Option<Vec<Self>> {
        if entries.iter().any(|(name, _)| name.is_some()) { return None; }
        Self::workbook_export(entries, compatible, FormulaMode::EditedWorkbook)
    }

    fn workbook_export(
        entries: &[(Option<String>, &Value)],
        compatible: impl Fn(usize, Cell, &str) -> bool,
        mode: FormulaMode,
    ) -> Option<Vec<Self>> {
        if entries.len() > 64 { return None; }
        let mut tables = Vec::new();
        let mut count = 0;
        for (_, block) in entries {
            let table = Self::export_table(block)?;
            count += table.width() * table.height();
            if count > 100_000 { return None; }
            tables.push(table);
        }
        let mut book = Book { tables: Vec::new(), names: Names::new(), count };
        let mut slots = Vec::with_capacity(count);
        let mut counts = Vec::new();
        for (i, table) in tables.iter().enumerate() {
            let region = Region { base: slots.len(), last: table.all().end };
            book.tables.push((region, table));
            if let Some(name) = &entries[i].0 {
                book.names.entry(name.to_lowercase()).and_modify(|v| *v = None)
                    .or_insert(Some(region));
            }
            let mut formulas = 0;
            Self::append_slots(table, Some(&|at, raw| compatible(i, at, raw)),
                &mut slots, &mut formulas, true);
            counts.push(formulas);
        }
        let mut budget = Budget {
            bytes: MAX_SOURCE_BYTES, steps: MAX_TOTAL_STEPS, mode,
        };
        for index in 0..count {
            if matches!(slots[index], Slot::Waiting) {
                budget.calculate(&book, &mut slots, index);
            }
        }
        let mut slots = slots.into_iter();
        Some(tables.into_iter().zip(counts).map(|(table, formulas)| {
            let slots: Vec<_> = slots.by_ref().take(table.width() * table.height()).collect();
            let errors = slots.iter().filter(|v| matches!(v, Slot::Done(Err(_)))).count();
            Self { table, slots, formulas, errors }
        }).collect())
    }

    pub fn calculate(table: &Table) -> Self {
        Self::calculate_with(table, None, None)
    }

    pub fn with_sheets(table: &Table, sheets: Option<&super::workbook::Sheets>) -> Self {
        Self::calculate_with(table, None, sheets)
    }

    fn calculate_with(
        active: &Table,
        workbook: Option<&dyn Fn(Cell, &str) -> bool>,
        sheets: Option<&super::workbook::Sheets>,
    ) -> Self {
        let book = Book::new(active, sheets);
        let active_len = active.width() * active.height();
        let mut slots = Vec::with_capacity(book.count);
        let mut formulas = 0;
        for &(region, table) in &book.tables {
            Self::append_slots(table, workbook, &mut slots, &mut formulas, region.base == 0);
        }
        let mut budget = Budget {
            bytes: MAX_SOURCE_BYTES, steps: MAX_TOTAL_STEPS,
            mode: if workbook.is_some() { FormulaMode::Workbook } else { FormulaMode::Local },
        };
        // Calculate other sheets only as dependencies, under the active
        // preview's shared step, source and depth limits.
        for index in 0..active_len {
            if matches!(slots[index], Slot::Waiting) {
                budget.calculate(&book, &mut slots, index);
            }
        }
        slots.truncate(active_len);
        let errors = slots.iter().filter(|v| matches!(v, Slot::Done(Err(_)))).count();
        Self { table: active.clone(), slots, formulas, errors }
    }

    fn append_slots(
        table: &Table,
        workbook: Option<&dyn Fn(Cell, &str) -> bool>,
        slots: &mut Vec<Slot>,
        formulas: &mut usize,
        active: bool,
    ) {
        let width = table.width();
        for row in 0..table.height() {
            for column in 0..width {
                let value = table.value(row, column);
                let text = value.as_str();
                let formula = row > 0 && text.is_some_and(|s| s.starts_with('='));
                if formula && active { *formulas += 1; }
                slots.push(if workbook.zip(text).is_some_and(|(ok, s)| !ok(Cell { row, column }, s)) {
                    // A dependent calculation must not get a cached value from
                    // an input whose Excel type would change the calculation.
                    if formula { Slot::Done(Err(Error::Value)) } else { Slot::Unrepresentable }
                } else if formula {
                    Slot::Waiting
                } else if text == Some("") {
                    Slot::Plain(Scalar::Empty)
                } else if value.is_null() {
                    // Preserve the previous nonnumeric behavior of null while
                    // allowing COUNTBLANK to recognize an empty table cell.
                    Slot::Plain(Scalar::EmptyNull)
                } else if text.is_some_and(|s| s.trim().is_empty()) {
                    Slot::Plain(Scalar::Blank)
                } else if row == 0 {
                    Slot::Plain(Scalar::Text)
                } else {
                    Slot::Plain(number(value).map_or(Scalar::Text, Scalar::Number))
                });
            }
        }
    }

    pub fn is_for(&self, table: &Table) -> bool {
        Arc::ptr_eq(&self.table.block, &table.block)
    }

    pub fn counts(&self) -> (usize, usize) { (self.formulas, self.errors) }

    pub fn next_error(&self, after: Cell) -> Option<Cell> {
        let start = self.table.field(after)? + 1;
        let width = self.table.width();
        let index = (start..self.slots.len()).chain(0..start)
            .find(|&i| matches!(self.slots[i], Slot::Done(Err(_))))?;
        Some(Cell { row: index / width, column: index % width })
    }

    pub fn result(&self, cell: Cell) -> Option<Result<f64>> {
        match self.slots.get(self.table.field(cell)?)? {
            Slot::Done(value) => Some(*value),
            _ => None,
        }
    }

    pub fn display(&self, cell: Cell) -> Option<String> {
        self.result(cell).map(|result| match result {
            Ok(n) => ryu_js::Buffer::new().format_finite(n).to_owned(),
            Err(error) => error.code().to_owned(),
        })
    }

    pub fn summary(&self, selection: Selection) -> String {
        self.table.summary_with(selection, Some(self))
    }

    pub fn copy_values(&self, selection: Selection, format: Format) -> Option<String> {
        self.table.copy_with(selection, format, |cell| {
            self.result(cell).map(|result| match result {
                Ok(n) => Value::from(n),
                Err(error) => Value::from(error.code()),
            })
        })
    }
}
