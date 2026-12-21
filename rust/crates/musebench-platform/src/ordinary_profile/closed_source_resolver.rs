// A star export contributes a candidate only when every reachable route
// agrees. A barrel missing from this index could introduce another candidate.
#[derive(Clone, Copy)]
enum Resolution<'a> {
    NoneFound,
    Found(&'a Module, &'a str),
    Conflict,
    Unverified,
}

impl<'a> Resolution<'a> {
    fn matches(self, root: &Module, symbol: &str) -> bool {
        matches!(self, Self::Found(module, name) if std::ptr::eq(module, root) && name == symbol)
    }

    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Conflict, _) | (_, Self::Conflict) => Self::Conflict,
            (Self::Unverified, _) | (_, Self::Unverified) => Self::Unverified,
            (Self::NoneFound, value) | (value, Self::NoneFound) => value,
            (Self::Found(module, name), next) if next.matches(module, name) => next,
            _ => Self::Conflict,
        }
    }
}

struct Resolver<'a> {
    files: &'a Files,
    cancel: &'a AtomicBool,
    deadline: Instant,
    remaining: usize,
    paths: BTreeMap<(&'a str, &'a str), Option<&'a Module>>,
    answers: BTreeMap<(&'a str, &'a str, bool), Resolution<'a>>,
}

impl<'a> Resolver<'a> {
    fn new(files: &'a Files, cancel: &'a AtomicBool, deadline: Instant) -> Self {
        Self { files, cancel, deadline, remaining: MAX_LINKS * 8,
            paths: BTreeMap::new(), answers: BTreeMap::new() }
    }

    fn stopped(&self) -> bool {
        self.remaining == 0 || self.cancel.load(MemoryOrder::Acquire) || Instant::now() >= self.deadline
    }

    fn destination(&mut self, file: &'a Module, path: &'a str) -> Option<&'a Module> {
        let files = self.files;
        let base = file.source.path.as_str();
        *self.paths.entry((base, path)).or_insert_with(|| target(files, base, path))
    }

    fn find(&mut self, file: &'a Module, name: &'a str, exported: bool) -> Resolution<'a> {
        let key = (file.source.path.as_str(), name, exported);
        if let Some(cached) = self.answers.get(&key) { return *cached; }
        // Memoize only a complete walk. A partial result inside a cycle
        // depends on which modules the caller happened to visit first.
        let answer = self.walk(file, name, exported);
        if self.answers.len() < MAX_LINKS { self.answers.insert(key, answer); }
        answer
    }

    fn walk(&mut self, file: &'a Module, name: &'a str, exported: bool) -> Resolution<'a> {
        use Resolution::*;
        let mut queue = VecDeque::from([(file, name, exported, 0usize)]);
        let mut visited = BTreeSet::new();
        let mut answer = NoneFound;
        while let Some((module, word, public, depth)) = queue.pop_front() {
            if self.stopped() { return Unverified; }
            self.remaining -= 1;
            if !visited.insert((module.source.path.as_str(), word, public)) { continue; }
            if depth >= 16 { return Unverified; }
            if public && word == "*" {
                answer = answer.merge(Found(module, "*"));
                continue;
            }
            let binding = if public { module.exports.get(word) } else { module.imports.get(word) };
            if let Some(binding) = binding {
                // An explicit export always masks star exports, including
                // when its own source is unresolved or outside the project.
                if binding.name.is_empty() || !public && module.declarations.contains_key(word) {
                    return Conflict;
                }
                let next = match &binding.from {
                    Some(path) => {
                        let Some(next) = self.destination(module, path) else { return Unverified };
                        next
                    }
                    None => module,
                };
                queue.push_back((next, binding.name.as_str(), binding.from.is_some(), depth + 1));
            } else if !public {
                if !module.declarations.contains_key(word) { return Unverified; }
                answer = answer.merge(Found(module, word));
            } else if word != "default" {
                for path in &module.stars {
                    if self.stopped() || queue.len() >= MAX_LINKS { return Unverified; }
                    self.remaining -= 1;
                    let Some(next) = self.destination(module, path) else { return Unverified };
                    queue.push_back((next, word, true, depth + 1));
                }
            }
            if matches!(answer, Conflict) { break; }
        }
        answer
    }

    fn origin(&mut self, file: &'a Module, query: &'a str) -> Resolution<'a> {
        use Resolution::*;
        if let Some((object, member)) = query.split_once('.') {
            return match self.find(file, object, false) {
                Found(module, "*") => self.find(module, member, true),
                Found(..) => NoneFound,
                other => other,
            };
        }
        let mut answer = NoneFound;
        if file.declarations.contains_key(query) || file.imports.contains_key(query) {
            answer = self.find(file, query, false);
        }
        if file.exports.contains_key(query) {
            answer = answer.merge(self.find(file, query, true));
        }
        // Users can select either spelling in "import {old as new}" or
        // "export {old as new} from ...". Distinct roots are ambiguous.
        for (alias, binding) in &file.imports {
            if binding.name == query && alias != query {
                answer = answer.merge(self.find(file, alias, false));
            }
        }
        for (alias, binding) in &file.exports {
            if binding.name == query && alias != query {
                answer = answer.merge(self.find(file, alias, true));
            }
        }
        if matches!(answer, NoneFound) && !file.stars.is_empty() {
            answer = self.find(file, query, true);
        }
        answer
    }
}
