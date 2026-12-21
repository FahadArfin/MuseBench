// Explicit TypeScript heritage is resolved only within the scanned module graph.
// The index never follows file paths outside it or attempts structural typing.
struct BaseClause {
    derived: String,
    base: String,
    member: Option<String>,
    interface: bool,
}

fn skip_type_arguments(tokens: &[Token<'_>], i: &mut usize) -> Option<()> {
    if tokens.get(*i)?.word != "<" { return Some(()); }
    let mut depth = 0usize;
    loop {
        let t = tokens.get(*i)?;
        *i += 1;
        match t.word {
            "<" => depth += 1,
            ">" => {
                depth = depth.checked_sub(1)?;
                if depth == 0 { return Some(()); }
            }
            ";" | "{" | "}" | "=>" => return None,
            _ => {}
        }
    }
}

fn base_clauses(tokens: &[Token<'_>]) -> Option<Vec<BaseClause>> {
    let interface = tokens.first()?.word == "interface";
    let name = tokens.get(1).filter(|t| t.ident && t.word.len() <= 400)?;
    let mut i = 2;
    skip_type_arguments(tokens, &mut i)?;
    let mut out = Vec::new();
    for keyword in ["extends", "implements"] {
        if tokens.get(i)?.word != keyword { continue; }
        if interface && keyword == "implements" { return None; }
        i += 1;
        loop {
            let base = tokens.get(i).filter(|t| t.ident && t.word.len() <= 400)?;
            i += 1;
            let member = if tokens.get(i)?.word == "." {
                let local = tokens.get(i + 1).filter(|t| t.ident && t.word.len() <= 400)?;
                i += 2;
                Some(local.word.to_owned())
            } else { None };
            skip_type_arguments(tokens, &mut i)?;
            out.push(BaseClause {
                derived: name.word.to_owned(), base: base.word.to_owned(), member, interface,
            });
            if tokens.get(i)?.word != "," { break; }
            if !interface && keyword == "extends" { return None; }
            i += 1;
        }
    }
    (tokens.get(i)?.word == "{").then_some(out)
}

impl<'a> Resolver<'a> {
    // Reverse edges use the resolved declaration, never just its spelling.
    fn indirect_classes(&mut self, root: &'a Module, symbol: &'a str) -> Vec<(&'a Module, &'a str)> {
        type Key<'b> = (&'b str, &'b str);
        let mut edges = BTreeMap::<Key<'a>, Vec<(&'a Module, &'a BaseClause)>>::new();
        for file in self.files.values() {
            for clause in &file.bases {
                if self.stopped() { return Vec::new(); }
                self.remaining -= 1;
                let mut base = self.find(file, &clause.base, false);
                if let Some(member) = &clause.member {
                    let Resolution::Found(namespace, "*") = base else { continue; };
                    base = self.find(namespace, member, true);
                }
                if let Resolution::Found(module, name) = base {
                    edges.entry((&module.source.path, name)).or_default().push((file, clause));
                }
            }
        }
        let start = (root.source.path.as_str(), symbol);
        let mut seen = BTreeSet::from([start]);
        let mut pending = VecDeque::from([(start, 0)]);
        let mut classes = Vec::new();
        while let Some((key, depth)) = pending.pop_front() {
            let Some(children) = edges.get(&key) else { continue };
            for &(module, edge) in children {
                if self.stopped() { return classes; }
                self.remaining -= 1;
                let next = (module.source.path.as_str(), edge.derived.as_str());
                if !seen.insert(next) { continue; }
                // The direct hit retains its original implements/extends position.
                if depth > 0 && !edge.interface {
                    classes.push((module, edge.derived.as_str()));
                    if classes.len() > MAX_RESULTS { return classes; }
                }
                pending.push_back((next, depth + 1));
            }
        }
        classes
    }
}

