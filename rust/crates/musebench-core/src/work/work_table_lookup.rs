#[derive(Clone, Copy, PartialEq, Eq)]
enum Lookup {
    Index,
    Match,
    Vertical,
    Horizontal,
    Exact,
}

impl Lookup {
    fn parse(name: &str) -> Option<Self> {
        [
            ("INDEX", Self::Index),
            ("MATCH", Self::Match),
            ("VLOOKUP", Self::Vertical),
            ("HLOOKUP", Self::Horizontal),
            ("XLOOKUP", Self::Exact),
        ]
        .into_iter()
        .find_map(|(label, kind)| name.eq_ignore_ascii_case(label).then_some(kind))
    }
}

fn lookup_offset(value: Scalar, first: usize, last: usize) -> Result<usize> {
    let n = value.numeric()?;
    if n.fract() != 0. {
        return Err(Error::Value);
    }
    if n < 1. || n > (last - first + 1) as f64 {
        return Err(Error::Reference);
    }
    Ok(first + (n as usize - 1))
}

#[derive(Clone, Copy)]
struct ExactLookup {
    region: Region,
    range: Selection,
    output_region: Region,
    output: Selection,
    fallback: Option<usize>,
    reverse: bool,
}

impl Frame {
    // Exact XLOOKUP walks only the key vector and reads the corresponding
    // output cell after a match; suspended dependencies retain the cursor.
    fn xlookup_step(&mut self, plan: ExactLookup, slots: &[Slot]) -> Result<Option<Progress>> {
        let ExactLookup {
            region,
            range,
            output_region,
            output,
            fallback,
            reverse,
        } = plan;
        let cell = self
            .cursor
            .unwrap_or(if reverse { range.end } else { range.start });
        let key = self
            .values
            .last()
            .copied()
            .ok_or(Error::Syntax)?
            .numeric()?;
        let slot = region.base + cell.row * (region.last.column + 1) + cell.column;
        let matched = match *slots.get(slot).ok_or(Error::Reference)? {
            Slot::Waiting => return Ok(Some(Progress::Need(slot))),
            Slot::Active => return Err(Error::Cycle),
            Slot::Unrepresentable => return Err(Error::Value),
            Slot::Plain(Scalar::Number(n)) => n == key,
            Slot::Plain(_) => false,
            Slot::Done(n) => n? == key,
        };
        let vertical = range.start.column == range.end.column;
        if matched {
            let offset = if vertical {
                cell.row - range.start.row
            } else {
                cell.column - range.start.column
            };
            let target = if output.start.column == output.end.column {
                Cell {
                    row: output.start.row + offset,
                    column: output.start.column,
                }
            } else {
                Cell {
                    row: output.start.row,
                    column: output.start.column + offset,
                }
            };
            self.cursor = None;
            self.pop()?;
            self.code[self.pc] = Op::Read(output_region, target);
        } else if vertical
            && (if reverse {
                cell.row > range.start.row
            } else {
                cell.row < range.end.row
            })
        {
            self.cursor = Some(Cell {
                row: if reverse { cell.row - 1 } else { cell.row + 1 },
                ..cell
            });
        } else if !vertical
            && (if reverse {
                cell.column > range.start.column
            } else {
                cell.column < range.end.column
            })
        {
            self.cursor = Some(Cell {
                column: if reverse {
                    cell.column - 1
                } else {
                    cell.column + 1
                },
                ..cell
            });
        } else if let Some(target) = fallback {
            self.cursor = None;
            self.pop()?;
            self.pc = target;
        } else {
            return Err(Error::NotFound);
        }
        Ok(None)
    }

    // Spend one VM step per candidate. A pending dependency leaves the cursor
    // and stack intact. A hit becomes an ordinary read in this frame's private
    // instruction stream, so unrelated result cells are never evaluated.
    fn lookup_step(
        &mut self,
        kind: Lookup,
        region: Region,
        range: Selection,
        slots: &[Slot],
    ) -> Result<Option<Progress>> {
        let first = range.start;
        let last = range.end;
        if kind == Lookup::Index {
            let column = lookup_offset(self.pop()?, first.column, last.column)?;
            let row = lookup_offset(self.pop()?, first.row, last.row)?;
            self.code[self.pc] = Op::Read(region, Cell { row, column });
            return Ok(None);
        }

        let cell = self.cursor.unwrap_or(first);
        let (target, key) = match (kind, self.values.as_slice()) {
            (Lookup::Match, [.., key]) => (None, *key),
            (Lookup::Vertical, [.., key, index]) => {
                let column = lookup_offset(*index, first.column, last.column)?;
                (Some(Cell { column, ..cell }), *key)
            }
            (Lookup::Horizontal, [.., key, index]) => {
                let row = lookup_offset(*index, first.row, last.row)?;
                (Some(Cell { row, ..cell }), *key)
            }
            _ => return Err(Error::Syntax),
        };
        let key = key.numeric()?;
        let slot = region.base + cell.row * (region.last.column + 1) + cell.column;
        let matched = match *slots.get(slot).ok_or(Error::Reference)? {
            Slot::Waiting => return Ok(Some(Progress::Need(slot))),
            Slot::Active => return Err(Error::Cycle),
            Slot::Unrepresentable => return Err(Error::Value),
            Slot::Plain(Scalar::Number(n)) => n == key,
            Slot::Plain(_) => false,
            Slot::Done(n) => n? == key,
        };
        let along_rows =
            kind == Lookup::Vertical || (kind == Lookup::Match && first.column == last.column);
        if matched {
            self.cursor = None;
            self.pop()?;
            if let Some(target) = target {
                self.pop()?;
                self.code[self.pc] = Op::Read(region, target);
            } else {
                let offset = if along_rows {
                    cell.row - first.row
                } else {
                    cell.column - first.column
                };
                self.push(Scalar::Number((offset + 1) as f64))?;
                self.pc += 1;
            }
        } else if along_rows && cell.row < last.row {
            self.cursor = Some(Cell {
                row: cell.row + 1,
                ..cell
            });
        } else if !along_rows && cell.column < last.column {
            self.cursor = Some(Cell {
                column: cell.column + 1,
                ..cell
            });
        } else {
            return Err(Error::NotFound);
        }
        Ok(None)
    }
}

// Exact numeric lookups only. The evaluator owns dependency traversal and
// bounds; this parser emits numeric operands before the lookup instruction.
impl Parser<'_> {
    fn lookup_call(&mut self, kind: Lookup, depth: usize) -> Result<()> {
        if depth >= MAX_NESTING {
            return Err(Error::Limit);
        }
        if kind == Lookup::Index {
            let (region, range) = self.reference_range()?;
            if !self.take(b',') {
                return Err(Error::Syntax);
            }
            self.expression(0, depth)?;
            if self.take(b',') {
                self.expression(0, depth)?;
            } else {
                if range.start.column != range.end.column {
                    return Err(Error::Syntax);
                }
                self.emit(Op::Literal(1.))?;
            }
            if !self.take(b')') {
                return Err(Error::Syntax);
            }
            return self.emit(Op::Lookup(Lookup::Index, region, range));
        }
        self.expression(0, depth)?;
        if !self.take(b',') {
            return Err(Error::Syntax);
        }
        let (region, range) = self.reference_range()?;
        if kind == Lookup::Exact {
            if !self.take(b',') {
                return Err(Error::Syntax);
            }
            let (output_region, output) = self.reference_range()?;
            let vector_len = |r: Selection| {
                if r.start.column == r.end.column {
                    Some(r.end.row - r.start.row + 1)
                } else if r.start.row == r.end.row {
                    Some(r.end.column - r.start.column + 1)
                } else {
                    None
                }
            };
            if vector_len(range).is_none() || vector_len(range) != vector_len(output) {
                return Err(Error::Value);
            }
            let mut plan = ExactLookup {
                region,
                range,
                output_region,
                output,
                fallback: None,
                reverse: false,
            };
            let mut branch = None;
            if self.take(b',') {
                self.space();
                if self.peek() != Some(b',') {
                    // On a hit the result read falls through a jump over this
                    // expression; only a missing match enters the fallback.
                    let lookup = self.code.len();
                    self.emit(Op::XLookup(plan))?;
                    let jump = self.code.len();
                    self.emit(Op::Jump(0))?;
                    let fallback = self.code.len();
                    self.expression(0, depth)?;
                    branch = Some((lookup, jump, fallback));
                }
                if self.take(b',') {
                    self.space();
                    if !self.take(b'0') {
                        return Err(Error::Syntax);
                    }
                    self.space();
                    if self.take(b',') {
                        self.space();
                        plan.reverse = self.take(b'-');
                        if !self.take(b'1') {
                            return Err(Error::Syntax);
                        }
                        self.space();
                    }
                }
            }
            if !self.take(b')') {
                return Err(Error::Syntax);
            }
            if let Some((lookup, jump, fallback)) = branch {
                plan.fallback = Some(fallback);
                self.code[lookup] = Op::XLookup(plan);
                self.code[jump] = Op::Jump(self.code.len());
                return Ok(());
            }
            return self.emit(Op::XLookup(plan));
        }
        if matches!(kind, Lookup::Match)
            && range.start.row != range.end.row
            && range.start.column != range.end.column
        {
            return Err(Error::Value);
        }
        if !self.take(b',') {
            return Err(Error::Syntax);
        }
        if !matches!(kind, Lookup::Match) {
            self.expression(0, depth)?;
            if !self.take(b',') {
                return Err(Error::Syntax);
            }
        }
        // Do not evaluate an expression or accept approximate-match modes.
        self.space();
        if !self.take(b'0') {
            return Err(Error::Syntax);
        }
        self.space();
        if !self.take(b')') {
            return Err(Error::Syntax);
        }
        self.emit(Op::Lookup(kind, region, range))
    }
}

#[cfg(test)]
#[test]
fn numeric_lookup_parser_requires_exact_mode_and_valid_shape() {
    let last = Cell { row: 9, column: 3 };
    for input in [
        "INDEX(A1:A4,2)",
        "INDEX(A1:B4,2,1)",
        "MATCH(4,A1:A4,0)",
        "MATCH(4,A1:D1,0)",
        "VLOOKUP(4,A1:B4,2,0)",
        "HLOOKUP(4,A1:D2,2,0)",
    ] {
        assert!(Parser::parse(input, last, true).is_ok(), "{input}");
        assert!(
            Parser::parse(input, last, false).is_err(),
            "workbook admission: {input}"
        );
    }
    for input in [
        "INDEX(A1:B4,2)",
        "MATCH(4,A1:B4,0)",
        "MATCH(4,A1:A4,1)",
        "MATCH(4,A1:A4,0+0)",
        "VLOOKUP(4,A1:B4,2,1)",
        "VLOOKUP(4,A1:B4,2)",
        "HLOOKUP(4,A1:D2,2,FALSE)",
    ] {
        assert!(Parser::parse(input, last, true).is_err(), "{input}");
    }
}
