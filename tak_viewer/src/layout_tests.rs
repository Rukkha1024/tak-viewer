//! Check written paths, including macro arguments and all platform conditions.
//! Follow crate/self/super, inline modules, explicit and grouped imports, renames,
//! re-exports and scoped module or enum globs. Resolve prefixes as types or modules.
//! A terminal name can be a value, including a function with explicit generic arguments.
//! Check roots against local names, imports, dependencies and the standard prelude.
//! Unsupported imports, ambiguous names, unresolved roots and unfollowed globs fail
//! with file and line. Dependency checks exclude test files and test-only items.
//! No type inference, macro expansion or discovery of paths outside the crate's source.
//! Once a root is known, keep unindexed member names as written for the layer check.
//! See docs/architecture.md#where-a-new-file-goes.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const GUIDE: &str = "docs/architecture.md#where-a-new-file-goes";
const ORDER: &[&str] = &["command", "app", "pictures", "ui", "model", "storage", "platform"];
const ROOT_FILES: &[&str] = &["main.rs", "cli_docs_tests.rs", "layout_tests.rs"];

type Findings = BTreeMap<String, usize>;

#[derive(Default)]
struct Audit {
    names: Vec<String>,
    paths: Findings,
    directions: Findings,
    unresolved: Vec<String>,
    sizes: Findings,
}

fn names(entries: &BTreeSet<String>) -> Vec<String> {
    let required: BTreeSet<_> = ORDER.iter().chain(["anatomy"].iter()).map(|s| format!("{s}/"))
        .chain(ROOT_FILES.iter().map(|s| s.to_string())).collect();
    entries.symmetric_difference(&required).map(|s| {
        let problem = if entries.contains(s) { "unexpected" } else { "missing" };
        format!("src/{s}:1: root names: {problem} entry. No exception row allowed. See {GUIDE}")
    }).collect()
}

fn collect(dir: &Path, prefix: &str, entries: &mut BTreeSet<String>, files: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        let mut name = format!("{prefix}{}", entry.file_name().to_str().unwrap());
        if kind.is_dir() {
            name.push('/');
        }
        if prefix.is_empty() {
            entries.insert(name.clone());
        }
        if kind.is_dir() {
            collect(&entry.path(), &name, entries, files);
        } else if kind.is_file() {
            files.insert(name, fs::read_to_string(entry.path()).unwrap());
        }
    }
}

fn audit() -> &'static Audit {
    static RESULT: OnceLock<Audit> = OnceLock::new();
    RESULT.get_or_init(|| {
        let mut entries = BTreeSet::new();
        let mut files = BTreeMap::new();
        collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut entries, &mut files);
        inspect(&entries, &files)
    })
}

// Keep literals as single tokens for path attributes and file macro arguments.
struct Tokens<'a> {
    word: Vec<&'a str>,
    line: Vec<usize>,
    end: Vec<usize>,
}

fn ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn literal_len(s: &str) -> Option<usize> {
    let rest = s.strip_prefix(['b', 'c']).unwrap_or(s);
    if let Some(raw) = rest.strip_prefix('r') {
        let body = raw.trim_start_matches('#');
        if let Some(contents) = body.strip_prefix('"') {
            let closing = format!("\"{}", &raw[..raw.len() - body.len()]);
            return Some(s.len() - contents.len() + contents.find(&closing).unwrap() + closing.len());
        }
    }
    let quote = rest.chars().next()?;
    if !matches!(quote, '"' | '\'') {
        return None;
    }
    let contents = &rest[1..];
    if quote == '\'' && contents.starts_with(ident) && !contents.trim_start_matches(ident).starts_with('\'') {
        return Some(s.len() - contents.trim_start_matches(ident).len());
    }
    let mut escaped = false;
    for (i, c) in contents.char_indices() {
        if !escaped && c == quote {
            return Some(s.len() - contents.len() + i + 1);
        }
        escaped = !escaped && c == '\\';
    }
    panic!("unterminated literal near {rest:.40}");
}

fn lex(mut s: &str) -> Tokens<'_> {
    let mut t = Tokens { word: vec![], line: vec![], end: vec![] };
    let mut stack = Vec::new();
    let mut line = 1;
    while !s.is_empty() {
        let start = s;
        if s.starts_with("//") {
            s = &s[s.find('\n').unwrap_or(s.len())..];
        } else if s.starts_with("/*") {
            s = &s[2..];
            let mut depth = 1;
            while depth > 0 {
                if let Some(tail) = s.strip_prefix("*/") {
                    depth -= 1;
                    s = tail;
                } else if let Some(tail) = s.strip_prefix("/*") {
                    depth += 1;
                    s = tail;
                } else {
                    s = &s[s.chars().next().unwrap().len_utf8()..];
                }
            }
        } else if s.starts_with(char::is_whitespace) {
            s = s.trim_start();
        } else {
            let n = if let Some(len) = literal_len(s) {
                len
            } else if s.starts_with("::") || s.starts_with("r#") {
                2
            } else if s.starts_with(ident) {
                s.len() - s.trim_start_matches(ident).len()
            } else {
                s.chars().next().unwrap().len_utf8()
            };
            let (word, tail) = s.split_at(n);
            s = tail;
            if word == "r#" {
                continue;
            }
            let i = t.word.len();
            t.word.push(word);
            t.line.push(line);
            t.end.push(i);
            match word {
                "(" | "[" | "{" => stack.push(i),
                ")" | "]" | "}" => t.end[stack.pop().unwrap()] = i,
                _ => {}
            }
        }
        line += start[..start.len() - s.len()].matches('\n').count();
    }
    t
}

fn module(file: &str) -> String {
    let name = file.trim_end_matches(".rs");
    if name == "main" { return String::new(); }
    name.strip_suffix("/mod").unwrap_or(name).replace('/', "::")
}

fn join(base: &str, name: &str) -> String {
    if base.is_empty() { name.into() } else { format!("{base}::{name}") }
}

fn sibling(file: &str, arg: &str) -> String {
    let mut parts: Vec<_> = file.split('/').collect();
    parts.pop();
    for part in arg.split('/') {
        match part {
            ".." => { parts.pop(); }
            "." => {}
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn requires_test(attr: &[&str]) -> bool {
    if matches!(attr, ["test"] | ["cfg", "(", "test", ")"]) {
        return true;
    }
    let ["cfg", "(", "all", "(", args @ .., ")", ")"] = attr else { return false };
    let mut depth = 0;
    for s in args {
        match *s {
            "(" => depth += 1,
            ")" => depth -= 1,
            "test" if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

impl Tokens<'_> {
    fn item_end(&self, mut i: usize) -> usize {
        let w = &self.word;
        let start = i;
        let mut named_item = false;
        while i < w.len() {
            match w[i] {
                // Generic parameters and where clauses can contain top-level commas.
                "impl" | "struct" | "enum" | "trait" | "type" | "union" => named_item = true,
                "fn" if w.get(i + 1).is_some_and(|name| name.starts_with(ident)) => named_item = true,
                "," if !named_item => return i + 1,
                ";" => return i + 1,
                "}" => return i,
                "{" if !w[start..i].contains(&"use") => return self.end[i] + 1,
                _ => {}
            }
            i = self.end[i] + 1;
        }
        i
    }

    // Path checks cover test code too. Mark test items before collecting dependencies.
    fn tests(&self, file: &str, paths: &mut Findings, excluded: &mut BTreeSet<String>) -> Vec<bool> {
        let w = &self.word;
        let mut skip = vec![false; w.len()];
        for (i, &word) in w.iter().enumerate() {
            let mut record = |kind: &str, arg: &str| {
                paths.entry(format!("{file}, {kind} {arg}")).or_insert(self.line[i]);
            };
            if word == "include" && w.get(i + 1) == Some(&"!") {
                let expr = &w[i + 3..self.end[i + 2]];
                let arg = expr[0].split('"').nth(1);
                if let Some(path) = arg {
                    if path.ends_with(".rs") {
                        record("paste", path);
                        if skip[i] {
                            excluded.insert(sibling(file, path));
                        }
                    }
                } else {
                    record("paste", &expr.concat());
                }
            }
            if word != "#" || w.get(i + 1) != Some(&"[") {
                continue;
            }
            let end = self.end[i + 1];
            let attr = &w[i + 2..end];
            for triple in attr.windows(3) {
                if let ["path", "=", value] = triple {
                    record("attribute", value.split('"').nth(1).unwrap_or(value));
                }
            }
            if requires_test(attr) {
                let mut j = end + 1;
                while w.get(j..j + 2) == Some(&["#", "["]) {
                    j = self.end[j + 1] + 1;
                }
                skip[i..self.item_end(j)].fill(true);
            }
        }
        skip
    }

    // One leaf per import. A malformed or unsupported branch invalidates the whole tree.
    fn imports(&self, mut i: usize, stop: usize, mut prefix: String, out: &mut Vec<(String, String, usize)>) -> bool {
        let w = &self.word;
        if i >= stop { return false; }
        let mut line = self.line[i];
        if w[i] == "::" && prefix.is_empty() {
            prefix.push_str("::");
            i += 1;
        }
        while i < stop {
            let word = w[i];
            if word == "{" {
                let right = self.end[i];
                if right + 1 != stop || right == i + 1 { return false; }
                let mut child = i + 1;
                i = child;
                while i <= right {
                    if i == right || w[i] == "," {
                        if child == i && i != right { return false; }
                        if child < i && !self.imports(child, i, prefix.clone(), out) { return false; }
                        child = i + 1;
                    }
                    i = self.end[i] + 1;
                }
                return true;
            }
            if word == "*" {
                if i + 1 != stop || prefix.is_empty() || prefix == "::" { return false; }
                out.push(("*".into(), join(&prefix, "*"), self.line[i]));
                return true;
            }
            if !word.starts_with(ident) || word == "as" { return false; }
            if word != "self" || prefix.is_empty() {
                if prefix == "::" {
                    prefix.push_str(word);
                } else {
                    prefix = join(&prefix, word);
                }
                line = self.line[i];
            } else if w.get(i + 1) == Some(&"::") {
                return false;
            }
            i += 1;
            if i == stop {
                let name = prefix.rsplit("::").next().unwrap().to_string();
                out.push((name, prefix, line));
                return true;
            }
            if w[i] == "as" && i + 2 == stop && w[i + 1].starts_with(ident) {
                out.push((w[i + 1].into(), prefix, line));
                return true;
            }
            if w[i] != "::" { return false; }
            i += 1;
        }
        false
    }

    // Keep type parameters local to the item's signature and body.
    fn parameters(&self, mut i: usize) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut depth = 1;
        let mut first = true;
        while let Some(&word) = self.word.get(i) {
            match word {
                ">" if depth == 1 => break,
                ">" => depth -= 1,
                "<" => depth += 1,
                "," if depth == 1 => first = true,
                _ if first => {
                    if word.starts_with(ident) && word != "const" { names.insert(word.into()); }
                    first = false;
                }
                _ => {}
            }
            i = self.end[i] + 1;
        }
        names
    }
}

// Only direct dependencies of the viewer, including platform-specific dependencies.
fn external(name: &str) -> bool {
    matches!(name, "std" | "core" | "tak_core" | "eframe" | "rfd" | "serde" | "serde_json"
        | "ron" | "same_file" | "sha2" | "base64" | "getrandom" | "png" | "egui_dock" | "raw_window_handle" | "windows_sys"
        | "windows" | "windows_core" | "winit" | "egui_winit" | "zstd" | "ab_glyph" | "ttf_parser" | "libc" | "objc2" | "objc2_foundation")
}

fn prelude(name: &str, space: Space) -> bool {
    if space == Space::Value {
        return matches!(name, "size_of" | "size_of_val" | "align_of" | "align_of_val" | "Some" | "None" | "Ok" | "Err");
    }
    matches!(name, "Self" | "bool" | "char" | "str" | "f32" | "f64" | "usize" | "isize"
        | "i8" | "i16" | "i32" | "i64" | "i128" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "Box" | "String" | "Vec" | "Option" | "Result"
        | "Default" | "Clone" | "Copy" | "Drop" | "Send" | "Sync" | "Sized" | "Unpin"
        | "AsMut" | "AsRef" | "From" | "Into" | "TryFrom" | "TryInto" | "ToOwned" | "ToString"
        | "Fn" | "FnMut" | "FnOnce" | "Eq" | "Ord" | "PartialEq" | "PartialOrd"
        | "Iterator" | "IntoIterator" | "DoubleEndedIterator" | "ExactSizeIterator" | "Extend"
        | "FromIterator" | "Future" | "IntoFuture")
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Space {
    Type,
    Value,
}

#[derive(Default)]
struct Scope {
    types: BTreeSet<String>,
    values: BTreeSet<String>,
    aliases: BTreeMap<String, BTreeSet<String>>,
    inherited: BTreeMap<String, BTreeSet<String>>,
}

struct Reference {
    file: String,
    line: usize,
    scope: String,
    path: String,
    prefix: bool,
}

#[derive(Default)]
struct Index {
    scopes: BTreeMap<String, Scope>,
    refs: Vec<Reference>,
    test_modules: BTreeSet<String>,
}

// Blocks have private keys. Only a bare name can walk out of a block.
// self and super are relative to the enclosing module, regardless of block depth.
fn absolute<'a>(scope: &'a str, path: &'a str) -> Option<(&'a str, &'a str, bool)> {
    let module = scope.split('#').next()?;
    let (head, tail) = path.split_once("::").unwrap_or((path, ""));
    match head {
        "crate" => Some(("", tail, true)),
        "self" => Some((module, tail, true)),
        "super" => {
            let mut base = module;
            let mut rest = path;
            while rest == "super" || rest.starts_with("super::") {
                if base.is_empty() { return None; }
                base = base.rsplit_once("::").map_or("", |(parent, _)| parent);
                rest = rest.split_once("::").map_or("", |(_, suffix)| suffix);
            }
            Some((base, rest, true))
        }
        _ => Some((scope, path, false)),
    }
}

impl Index {
    fn read(&mut self, file: &str, tokens: &Tokens<'_>, skip: &[bool]) {
        let w = &tokens.word;
        let mut scope = module(file);
        self.scopes.entry(scope.clone()).or_default();
        let mut stack = Vec::new();
        let mut i = 0;
        while i < w.len() {
            while stack.last().is_some_and(|(end, _)| *end <= i) {
                (_, scope) = stack.pop().unwrap();
            }
            let word = w[i];
            if skip[i] {
                if word == "mod" && i + 1 < w.len() {
                    self.test_modules.insert(join(&scope, w[i + 1]));
                }
                i += 1;
                continue;
            }
            // Lint identifiers in these attributes belong to the tool, not the module.
            if word == "#" && w.get(i + 1) == Some(&"[")
                && matches!(w.get(i + 2), Some(&("allow" | "warn" | "deny" | "forbid" | "expect"))) {
                i = tokens.end[i + 1] + 1;
                continue;
            }
            let item = matches!(word, "mod" | "fn" | "type" | "enum" | "struct" | "trait" | "const" | "static" | "union")
                && w.get(i + 1).is_some_and(|name| name.starts_with(ident));
            if item {
                let name = if word == "static" && w[i + 1] == "mut" {
                    w.get(i + 2).copied().unwrap_or("mut")
                } else { w[i + 1] };
                let names = self.scopes.get_mut(&scope).unwrap();
                if matches!(word, "fn" | "const" | "static") {
                    names.values.insert(name.into());
                } else {
                    names.types.insert(name.into());
                }
                if word == "mod" && w.get(i + 2) == Some(&"{") {
                    let child = join(&scope, name);
                    stack.push((tokens.end[i + 2] + 1, scope));
                    scope = child;
                    self.scopes.entry(scope.clone()).or_default();
                    i += 3;
                    continue;
                }
                if word == "enum" && w.get(i + 2) == Some(&"{") {
                    let variants = self.scopes.entry(join(&scope, name)).or_default();
                    let mut j = i + 3;
                    let mut first = true;
                    while j < tokens.end[i + 2] {
                        if first && w[j].starts_with(ident) {
                            variants.types.insert(w[j].into());
                            first = false;
                        }
                        if w[j] == "," { first = true; }
                        j = tokens.end[j] + 1;
                    }
                }
            }
            let angle = if word == "impl" { i + 1 } else { i + 2 };
            if (item || word == "impl") && w.get(angle) == Some(&"<") {
                let params = tokens.parameters(angle + 1);
                if !params.is_empty() {
                    let child = format!("{scope}#{i}");
                    stack.push((tokens.item_end(i), scope));
                    scope = child;
                    self.scopes.entry(scope.clone()).or_default().types.extend(params);
                }
            }
            match word {
                "{" => {
                    let child = format!("{scope}#{i}");
                    stack.push((tokens.end[i] + 1, scope));
                    scope = child;
                    self.scopes.entry(scope.clone()).or_default();
                }
                "use" => {
                    let mut imports = Vec::new();
                    let end = tokens.item_end(i);
                    if w[end - 1] != ";" || !tokens.imports(i + 1, end - 1, String::new(), &mut imports) {
                        imports = vec![("_".into(), format!("unsupported use {}", w[i + 1..end].concat()), tokens.line[i])];
                    }
                    for (alias, path, line) in imports {
                        let prefix = alias == "*";
                        if alias != "*" && alias != "_" {
                            self.scopes.get_mut(&scope).unwrap().aliases.entry(alias).or_default().insert(path.clone());
                        }
                        self.refs.push(Reference { file: file.into(), line, scope: scope.clone(), path, prefix });
                    }
                    i = end;
                    continue;
                }
                "extern" if w.get(i + 1) == Some(&"crate") => {
                    self.refs.push(Reference { file: file.into(), line: tokens.line[i], scope: scope.clone(),
                        path: "unsupported extern crate".into(), prefix: false });
                }
                head if head.starts_with(ident) && w.get(i + 1) == Some(&"::")
                    && !(i > 0 && w[i - 1] == "." && w.get(i + 2) == Some(&"<")) => {
                    let start = i;
                    while i + 2 < w.len() && w[i + 1] == "::" && w[i + 2].starts_with(ident) {
                        i += 2;
                    }
                    let path = w[start..=i].concat();
                    // Leave the arguments for the main scan, including nested written paths.
                    let prefix = w.get(i + 1) == Some(&"::") && w.get(i + 2) != Some(&"<");
                    self.refs.push(Reference { file: file.into(), line: tokens.line[start], scope: scope.clone(), path, prefix });
                }
                _ => {}
            }
            i += 1;
        }
    }

    // Copy binding locations, not paths relative to the consumer. A later pass can then
    // follow a glob obtained through another glob. Keep distinct origins for ambiguity checks.
    fn inherit_aliases(&mut self) {
        // The sole external enum glob in product code. Its three variants are defined
        // in tak_core/src/edit/document/definitions.rs, outside the scanned viewer tree.
        self.scopes.entry("::tak_core::edit::DefinitionEdit".into()).or_default()
            .types.extend(["Rename".into(), "MoveTo".into(), "Delete".into()]);
        loop {
            let mut changed = false;
            for r in &self.refs {
                let Some(path) = r.path.strip_suffix("::*") else { continue };
                let Some(source) = self.target(&r.scope, path, true) else { continue };
                let Some(from) = self.scopes.get(&source) else { continue };
                let mut names = from.inherited.clone();
                for name in from.types.iter().chain(&from.values).chain(from.aliases.keys()) {
                    names.insert(name.clone(), BTreeSet::from([source.clone()]));
                }
                let dest = self.scopes.get_mut(&r.scope).unwrap();
                for (name, origins) in names {
                    // A local value shadows only values. Defer priority to lookup.
                    let entry = dest.inherited.entry(name).or_default();
                    let before = entry.len();
                    entry.extend(origins);
                    changed |= entry.len() != before;
                }
            }
            if !changed { return; }
        }
    }

    // Ok(None) means no binding in this namespace. A re-export can come back
    // through super::* in its declaring module. The loop adds no target.
    // Unbound cycles stay unresolved and distinct targets are ambiguous.
    fn binding(&self, scope: &str, name: &str, space: Space,
               seen: &mut BTreeSet<(String, Space)>) -> Result<Option<String>, ()> {
        let Some(names) = self.scopes.get(scope) else { return Ok(None) };
        let key = join(scope, name);
        let declared = match space { Space::Type => &names.types, Space::Value => &names.values };
        if declared.contains(name) { return Ok(Some(key)); }
        if !seen.insert((key.clone(), space)) { return Ok(None); }
        let mut targets = BTreeSet::new();
        if let Some(aliases) = names.aliases.get(name) {
            for alias in aliases {
                targets.extend(self.resolve(scope, alias, space, seen)?);
            }
        }
        if targets.is_empty() {
            for origin in names.inherited.get(name).into_iter().flatten() {
                targets.extend(self.binding(origin, name, space, seen)?);
            }
        }
        seen.remove(&(key, space));
        if targets.len() > 1 { return Err(()); }
        Ok(targets.pop_first())
    }

    fn resolve(&self, scope: &str, path: &str, terminal: Space,
               seen: &mut BTreeSet<(String, Space)>) -> Result<Option<String>, ()> {
        if let Some(rest) = path.strip_prefix("::") {
            return Ok(external(rest.split("::").next().unwrap()).then(|| path.into()));
        }
        let (mut base, rest, anchored) = absolute(scope, path).ok_or(())?;
        if rest.is_empty() { return Ok((terminal == Space::Type).then(|| base.into())); }
        let mut parts = rest.split("::").peekable();
        let head = parts.next().unwrap();
        let space = if parts.peek().is_some() { Space::Type } else { terminal };
        let mut target = loop {
            if let Some(found) = self.binding(base, head, space, seen)? {
                break found;
            }
            if anchored { return Ok(None); }
            if let Some((outer, _)) = base.rsplit_once('#') {
                base = outer;
            } else {
                if (space == Space::Type && external(head)) || prelude(head, space) {
                    break format!("::{head}");
                }
                return Ok(None);
            }
        };
        while let Some(name) = parts.next() {
            let space = if parts.peek().is_some() { Space::Type } else { terminal };
            if let Some(found) = self.binding(&target, name, space, seen)? {
                target = found;
            } else if self.scopes.get(&target).is_some_and(|s| s.types.contains(name) || s.values.contains(name)
                || s.aliases.contains_key(name) || s.inherited.contains_key(name)) {
                return Ok(None);
            } else {
                target = join(&target, name);
            }
        }
        Ok(Some(target))
    }

    fn target(&self, scope: &str, path: &str, prefix: bool) -> Option<String> {
        let mut seen = BTreeSet::new();
        if !prefix {
            if let Some(value) = self.resolve(scope, path, Space::Value, &mut seen).ok()? {
                return Some(value);
            }
        }
        self.resolve(scope, path, Space::Type, &mut seen).ok()?
    }

    fn check(&self, excluded: &BTreeSet<String>, errors: &mut Vec<String>) -> Findings {
        let mut rows = Findings::new();
        for r in &self.refs {
            let file = &r.file;
            let Some((from, _)) = file.split_once('/') else { continue };
            if excluded.contains(file) { continue; }
            let glob = r.path.strip_suffix("::*");
            let resolved = self.target(&r.scope, glob.unwrap_or(&r.path), r.prefix);
            let Some(mut target) = resolved.filter(|s| glob.is_none() || self.scopes.contains_key(s)) else {
                errors.push(format!("{file}:{}: dependency direction: cannot resolve '{}'. See {GUIDE}", r.line, r.path));
                continue;
            };
            if glob.is_some() { target = join(&target, "*"); }
            let to = target.split("::").next().unwrap();
            if forbidden(from, to) {
                let (parent, name) = target.rsplit_once("::").unwrap_or(("crate", &target));
                rows.entry(format!("{file}, {parent}, {name}")).or_insert(r.line);
            }
        }
        rows
    }
}

fn forbidden(from: &str, to: &str) -> bool {
    let rank = |layer: &str| ORDER.iter().position(|s| *s == layer);
    match (rank(from), rank(to)) {
        (Some(a), Some(b)) => a > b,
        (_, Some(b)) if from == "anatomy" => b < 4,
        _ => false,
    }
}

fn inspect(entries: &BTreeSet<String>, files: &BTreeMap<String, String>) -> Audit {
    let mut result = Audit { names: names(entries), ..Audit::default() };
    let mut excluded = BTreeSet::new();
    let mut index = Index::default();
    for (file, source) in files {
        if source.lines().count() > 1500 {
            result.sizes.insert(file.clone(), 1501);
        }
        if !file.ends_with(".rs") {
            continue;
        }
        let tokens = lex(source);
        let skip = tokens.tests(file, &mut result.paths, &mut excluded);
        let stem = file.trim_end_matches(".rs");
        if stem.ends_with("_tests") || stem.ends_with("/tests") || file.contains("/tests/") {
            excluded.insert(file.clone());
        }
        if !excluded.contains(file) {
            index.read(file, &tokens, &skip);
        }
    }
    for file in files.keys() {
        let name = module(file);
        if index.test_modules.iter().any(|m| name == *m || name.starts_with(&format!("{m}::"))) {
            excluded.insert(file.clone());
        }
    }
    index.inherit_aliases();
    result.directions = index.check(&excluded, &mut result.unresolved);
    result
}

// Each key identifies one exception. Line shifts do not create new exceptions.
fn compare(rule: &str, found: &Findings, rows: &str, first: usize) -> Vec<String> {
    let mut errors = Vec::new();
    let mut remaining = found.clone();
    let mut previous = "";
    for (offset, row) in rows.lines().enumerate() {
        let (key, owner) = row.rsplit_once(", ").unwrap_or((row, ""));
        let line = first + offset;
        if owner.is_empty() || key <= previous {
            errors.push(format!("layout_tests.rs:{line}: {rule}: sort unique rows with owners. Check '{row}'. See {GUIDE}"));
        }
        if remaining.remove(key).is_none() {
            errors.push(format!("layout_tests.rs:{line}: {rule}: stale exception. Remove '{row}'. See {GUIDE}"));
        }
        previous = key;
    }
    for (key, line) in remaining {
        let file = key.split(',').next().unwrap();
        errors.push(format!("{file}:{line}: {rule}: fix the violation or add '{key}, task or reason'. See {GUIDE}"));
    }
    errors
}

fn check(errors: Vec<String>) {
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

// A result can arrive in an unrelated input frame. Include tuple structs,
// generic declarations and enum variants, regardless of the owning layer.
fn job_declarations<'a>(tokens: &Tokens<'a>) -> Vec<(&'a str, Vec<&'a str>, bool)> {
    let skip = tokens.tests("", &mut Findings::new(), &mut BTreeSet::new());
    let words = &tokens.word;
    let mut handles = BTreeSet::from(["Receiver", "JoinHandle"]);
    for (i, word) in words.iter().enumerate() {
        if skip[i] { continue; }
        match *word {
            "as" if i > 0 && handles.contains(words[i-1]) => { handles.insert(words[i+1]); }
            "type" if words.get(i+1).is_some() => {
                let declaration = &words[i..tokens.item_end(i)];
                if declaration.iter().any(|word| handles.contains(word)) {
                    handles.insert(words[i+1]);
                }
            }
            _ => {}
        }
    }
    let mut declarations = Vec::new();
    for (i, pair) in words.windows(2).enumerate() {
        if skip[i] || !matches!(pair[0], "struct" | "enum") { continue; }
        let body: Vec<_> = (i+2..tokens.item_end(i)).filter(|&j| !skip[j]).map(|j| words[j]).collect();
        let background = pair[1].ends_with("Job") || body.iter().any(|word| handles.contains(word));
        declarations.push((pair[1], body, background));
    }
    declarations
}

#[test]
fn background_work_detected_without_a_job_suffix() {
    let tokens = lex(r#"
        use std::sync::mpsc::Receiver as Rx;
        type Reply = Rx<String>;
        struct VsNewExport { rx: Receiver, count: usize }
        enum Pending<T> { Idle, Running(std::sync::mpsc::Receiver<T>) }
        struct Batch(Option<Rx<u32>>);
        struct Read { result: Reply }
        struct Task { worker: thread::JoinHandle<()> }
        struct NamedJob;
        struct Ordinary { #[cfg(test)] gate: Receiver<()>, text: String }
        // struct Old { rx: Receiver }
        #[cfg(test)] struct Fake(Receiver<()>);
    "#);
    let jobs: Vec<_> = job_declarations(&tokens).into_iter()
        .filter_map(|(name, _, background)| background.then_some(name)).collect();
    assert_eq!(jobs, ["VsNewExport", "Pending", "Batch", "Read", "Task", "NamedJob"]);
}

#[test]
fn action_jobs_keep_their_request() {
    let mut files = BTreeMap::new();
    collect(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), "", &mut BTreeSet::new(), &mut files);
    let mut required = BTreeMap::from([
        ("app/comment/types.rs", vec![("PendingTypes", "request")]),
        ("app/edit/dirty.rs", vec![("DirtyPrompt", "request")]),
        // Prepare and Edit share one slot ticket throughout the two-stage job.
        ("app/edit/mod.rs", vec![("MarkerUi", "edit_ticket")]),
        ("app/edit/run.rs", vec![("MarkerJob", "companion")]),
        ("app/edit/save_jobs.rs", vec![("SaveIntent", "request"), ("SaveJob", "request")]),
        ("app/files/c3d.rs", vec![("Job", "request")]),
        ("app/files/editor_batch.rs", vec![("PendingBatch", "request")]),
        ("app/files/file_ops.rs", vec![("Job", "request"), ("FolderFind", "request"), ("PendingOpen", "source")]),
        ("app/files/menu.rs", vec![("ProgressRead", "request")]),
        ("app/files/progress.rs", vec![("Job", "request")]),
        ("app/files/progress_batch.rs", vec![("Batch", "request")]),
        ("app/files/takm.rs", vec![("Job", "request")]),
        ("app/files/takm_batch.rs", vec![("Batch", "request"), ("RemoteConvert", "request")]),
        ("app/overlay/dirty.rs", vec![("OverlayDirty", "source")]),
        ("app/layout/agent/navigation.rs", vec![("LiveOpen", "origin")]),
        ("app/history/action_log.rs", vec![("ActionLog", "save_previews")]),
        ("app/history/watch/delete.rs", vec![("Task", "request")]),
        ("app/ssh.rs", vec![("RemoteRead", "request"), ("RemoteWriteJob", "request")]),
        ("model/views.rs", vec![("View", "fit_source"), ("View", "open_request")]),
        ("model/views/overlay.rs", vec![("OverlayLoad", "request")]),
        ("pictures/capture.rs", vec![("CaptureRun", "request")]),
    ]);
    // Only these internal workers are covered by an owning request or
    // maintain caches, render frames or run infrastructure without an action.
    let mut internal = BTreeSet::from([
        ("anatomy/cpu.rs", "Latest"), // Disposable frame and device work. CaptureRun owns save requests.
        ("anatomy/driver.rs", "Work"), ("anatomy/driver.rs", "GapWorker"),
        ("anatomy/driver.rs", "PoseJob"), ("anatomy/offscreen.rs", "Connection"),
        ("anatomy/offscreen.rs", "Share"),
        ("app/edit/bench.rs", "Pump"), ("app/edit/pattern.rs", "PatternState"),
        ("app/edit/save_jobs.rs", "C3dChoice"), // SaveIntent.request owns the dialog and its initial target check.
        ("app/files/editors.rs", "EditorCache"),
        ("app/files/progress.rs", "Work"), // Job.request
        ("app/files/takm.rs", "Phase"), // Job.request
        ("app/history/action_log_writer.rs", "Writer"),
        ("app/history/watch/bar.rs", "OldLogs"), // Reads rows for the open list. The click is logged at once.
        ("app/history/watch/delete.rs", "Held"), // Asks for the open list which recordings are in use.
        ("app/history/watch.rs", "Window"), // Standalone player reads the log before drawing.
        ("app/history/watch/catalog.rs", "Worker"), // Passive file cache, no user action.
        ("app/history/watch/saves.rs", "Writer"), // Standalone replay snapshots. Never a viewer command.
        ("app/layout/agent/navigation.rs", "Source"), // LiveOpen.origin
        ("app/mod.rs", "AppComments"), // Writer startup, independent of individual edits.
        ("platform/control.rs", "Inbox"), // Transport before agent_request dispatch.
        ("app/layout/hidden_work.rs", "HiddenWork"), ("app/mod.rs", "TakViewerApp"),
        ("model/body/worker.rs", "Running"), ("model/comment_types.rs", "Store"),
        ("model/device_filter.rs", "Device"), ("model/views/load.rs", "CommentState"),
        ("model/plates.rs", "Entry"), ("ui/graph/cells/cop.rs", "FloorMap"),
        ("model/views/load.rs", "Loaded"), // View.open_request
        ("pictures/capture.rs", "PendingImage"), // CaptureRun.request
        ("platform/desktop_drop.rs", "Hover"), ("platform/instances.rs", "Registration"),
        ("platform/update.rs", "Updater"),
        // Pipe to the mount helper. The Explorer Job owns the action request.
        ("storage/file_ops/freedesktop.rs", "Wsl"),
        ("storage/folder_reader.rs", "Reader"), ("storage/ssh.rs", "SshManager"),
        ("storage/take_progress.rs", "Worker"), ("storage/workspace.rs", "Workspace"),
        ("ui/explorer.rs", "ExplorerState"), ("ui/explorer/interaction.rs", "DiskEdit"),
        ("ui/graph/curves.rs", "Drawn"), ("ui/graph/curves.rs", "ShapeStream"),
        ("ui/graph/curves.rs", "HoverJob"), ("ui/graph/lanes.rs", "MarkerJob"),
    ]);
    for (file, text) in &files {
        if !file.ends_with(".rs") || file.ends_with("_tests.rs") || file.ends_with("/tests.rs") || file.contains("/tests/") {
            continue;
        }
        let mut listed = required.remove(file.as_str()).unwrap_or_default();
        let tokens = lex(text);
        for (name, body, background) in job_declarations(&tokens) {
            if background && !internal.remove(&(file.as_str(), name)) {
                assert!(listed.iter().any(|&(ty, _)| ty == name),
                    "{file}: new action job {name} needs a source field and test entry");
            }
            listed.retain(|&(ty, field)| {
                if ty != name { return true; }
                if field == "companion" { return false; }
                let expected = if field == "source" { "ActionSource" } else { "Request" };
                assert!(body.windows(2).enumerate().any(|(j, w)| {
                    w == [field, ":"] && body[j+2..].iter().take_while(|&&s| s != ",").any(|&s| s == expected)
                }), "{file}: {name}.{field} must retain {expected}");
                false
            });
        }
        assert!(listed.is_empty(), "{file}: missing action jobs {listed:?}");
    }
    assert!(required.is_empty(), "missing action job files {required:?}");
    assert!(internal.is_empty(), "remove stale internal workers {internal:?}");
}

#[test]
fn root_names() {
    check(audit().names.clone());
}

#[test]
fn anatomy_source_files_have_architecture_rows() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let guide = fs::read_to_string(root.join("../docs/architecture.md")).unwrap();
    for path in [
        "anatomy/cpu/bands.rs",
        "anatomy/cpu/coverage.rs",
        "anatomy/cpu/parity.rs",
        "anatomy/gpu/budget.rs",
        "anatomy/gpu/multi.rs",
        "anatomy/offscreen/egl.rs",
        "anatomy/probe/paired.rs",
        "anatomy/probe/quality.rs",
    ] {
        assert!(root.join("src").join(path).is_file(), "missing {path}");
        let prefix = format!("| `{path}` |");
        assert_eq!(guide.lines().filter(|line| line.starts_with(&prefix)).count(), 1, "{path}");
    }
}

#[test]
fn module_paths() {
    check(compare("module path", &audit().paths, PATHS.1, PATHS.0));
}

#[test]
fn disk_trash_modules_have_owners() {
    let guide = include_str!("../../docs/architecture.md");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["storage/file_ops/freedesktop.rs", "storage/file_ops/disk_tests.rs", "storage/file_ops/replay.rs"] {
        assert!(src.join(file).is_file() && guide.contains(&format!("`{file}`")), "{file}");
    }
}

#[test]
fn save_modules_have_owners() {
    let guide = include_str!("../../docs/architecture.md");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "app/edit/save_state.rs",
        "app/edit/integration_tests/timing_probe.rs",
        "app/tests/label_assignment/scene_marker_menu/save_during_edit.rs",
        "app/tests/label_assignment/ux_fixes/save_conflicts.rs",
    ] {
        assert!(src.join(file).is_file() && guide.contains(&format!("`{file}`")), "{file}");
    }
}

#[test]
fn dependency_direction() {
    let mut errors = audit().unresolved.clone();
    errors.extend(compare("dependency direction", &audit().directions, DIRECTIONS.1, DIRECTIONS.0));
    check(errors);
}

#[test]
fn file_size() {
    check(compare("file over 1500 lines", &audit().sizes, SIZES.1, SIZES.0));
}

#[test]
fn update_and_orbit_modules_use_the_shared_layers() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "app/scene_tab.rs", "app/tests/orbit_tabs.rs", "command/update.rs",
        "platform/update.rs", "platform/update/cli.rs", "platform/update/channel.rs",
        "platform/update/messages.rs", "platform/update/public.rs",
        "platform/update/public/cleanup.rs", "platform/update/public/swap.rs",
    ] {
        assert!(src.join(file).is_file(), "missing {file}. See {GUIDE}");
    }
}

#[test]
fn exception_accounting() {
    let found = Findings::from([("ui/a.rs, app, run".into(), 7)]);
    let diff = |rows| compare("direction", &found, rows, 42);
    assert!(diff("ui/a.rs, app, run, T13").is_empty());
    assert!(diff("")[0].contains("ui/a.rs:7"));
    assert!(diff("ui/a.rs, app, run, T13\nui/z.rs, app, x, T13")[0].contains("stale"));
    assert_eq!(diff("ui/a.rs, app, wrong, T13").len(), 2);
    assert!(!diff("ui/a.rs, app, run, T13\nui/a.rs, app, run, T13").is_empty());

    // Independent of PATHS so removing a real row fails only module_paths.
    let source = concat!("#[cfg(test)]\n#[", "path = \"tests/tab_wheel.rs\"] mod tab_wheel;");
    let paths = fixture("app/mod.rs", source).paths;
    let key = "app/mod.rs, attribute tests/tab_wheel.rs";
    let row = format!("{key}, T6");
    assert!(compare("module path", &paths, &row, 42).is_empty());
    assert_eq!(compare("module path", &paths, "", 42), [
        format!("app/mod.rs:2: module path: fix the violation or add '{key}, task or reason'. See {GUIDE}")
    ], "missing");
    let extra = "app/mod.rs, paste extra.rs, T6";
    assert_eq!(compare("module path", &paths, &format!("{row}\n{extra}"), 42), [
        format!("layout_tests.rs:43: module path: stale exception. Remove '{extra}'. See {GUIDE}")
    ], "stale");
}

fn fixture(file: &str, source: &str) -> Audit {
    let mut entries: BTreeSet<String> = ORDER.iter().chain(["anatomy"].iter()).map(|s| format!("{s}/"))
        .chain(ROOT_FILES.iter().map(|s| s.to_string())).collect();
    if !file.contains('/') { entries.insert(file.into()); }
    let files = BTreeMap::from([
        ("main.rs".into(), "mod command; mod app; mod model; mod ui; use self::command::{headless, bench_load};".into()),
        ("command/mod.rs".into(), "pub(crate) mod headless; pub(crate) mod bench_load;".into()),
        ("command/headless.rs".into(), "pub(crate) const CLEAR: u8 = 0;".into()),
        ("command/bench_load.rs".into(), "pub(crate) struct ProcessMemory;".into()),
        (file.into(), source.into()),
    ]);
    inspect(&entries, &files)
}

// Compare the entire set for each input, including the file, line and rule.
fn trial(label: &str, file: &str, source: &str, expected: &[String]) {
    let result = fixture(file, source);
    let mut actual = result.names;
    actual.extend(result.unresolved);
    for (rule, rows) in [
        ("module path", result.paths),
        ("dependency direction", result.directions),
        ("file over 1500 lines", result.sizes),
    ] {
        actual.extend(compare(rule, &rows, "", 1));
    }
    assert_eq!(actual, expected, "{label}");
}

#[test]
fn reader_fixtures() {
    // Build the example macros at runtime. The export check scans even quoted source for assets.
    let files = BTreeMap::from([
        ("main.rs".into(), "mod command; mod app; mod model; mod ui; use self::command::headless; pub use crate::app as actions;".into()),
        ("app/mod.rs".into(), "mod input; use self::input::keys; pub use keys::pressed;".into()),
        ("app/input/keys.rs".into(), "use crate::app::*; pub fn pressed() {}".into()),
        ("ui/mod.rs".into(), r###"
            use crate::app::pressed;
            pub use crate::{actions as a, app::{start, input::{self as keys, focus as f}}};
            mod nested {
                mod inner {
                    use super::super::keys::other;
                    fn run<'a>(_: &'a str) {
                        crate::headless::run();
                        self::other::call();
                        super::super::a::go();
                        let _ = ("crate::app::no", r##" " crate::app::no "##, '}', b'{');
                        /* /* crate::app::no */ */ // crate::app::no
                    }
                }
            }
            #[cfg(test)] mod fake { use crate::app::no; PASTE!("pasted.rs"); }
            #[test] fn example() { crate::app::no(); }
            #[cfg(test)] mod checks;
            #[cfg(all(windows, test))] use crate::app::no;
            #[cfg(any(test, windows))] use crate::app::also_windows;
            mod via_glob { use super::*; fn example() { keys::stop(); } }
            #[PATH = "old.rs"] mod legacy;
            PASTE_str!("a.rs"); PASTE_bytes!("b.rs");
        "###.replace("PASTE", "include").replace("PATH", "path")),
        ("ui/pasted.rs".into(), "use crate::app::no;".into()),
        ("ui/checks.rs".into(), "use crate::app::no;".into()),
        ("ui/tests.rs".into(), "use crate::app::no;".into()),
        ("platform/os.rs".into(), "#[cfg(windows)] use crate::ui::f as focus;".into()),
        ("anatomy/mod.rs".into(), "use crate::{ui::draw, model::allowed};".into()),
        ("storage/long.rs".into(), "\n".repeat(1501)),
    ]);
    let report = inspect(&BTreeSet::from(["extra.rs".into()]), &files);
    assert!(report.unresolved.is_empty(), "{:?}", report.unresolved);
    assert!(report.names.iter().any(|s| s.contains("extra.rs")));
    assert_eq!(report.sizes, Findings::from([("storage/long.rs".into(), 1501)]));
    assert_eq!(report.paths.keys().collect::<Vec<_>>(), ["ui/mod.rs, attribute old.rs", "ui/mod.rs, paste pasted.rs"]);
    let expected = [
        "anatomy/mod.rs, ui, draw", "platform/os.rs, app::input, focus",
        "ui/mod.rs, app, input", "ui/mod.rs, app, start", "ui/mod.rs, app, go",
        "ui/mod.rs, app::input, focus", "ui/mod.rs, app::input, other",
        "ui/mod.rs, app::input::keys, pressed",
        "ui/mod.rs, app::input::other, call", "ui/mod.rs, command::headless, run",
        "ui/mod.rs, crate, app", "ui/mod.rs, app, also_windows", "ui/mod.rs, app::input, stop",
    ];
    assert_eq!(report.directions.into_keys().collect::<BTreeSet<_>>(), expected.map(String::from).into());

    trial("root", "rogue.rs", "// extra\n", &[
        format!("src/rogue.rs:1: root names: unexpected entry. No exception row allowed. See {GUIDE}")
    ]);
    let probe = "ui/t4_probe.rs";
    trial("path", probe, concat!("#[", "path = \"surprise.rs\"] mod surprise;\n"), &[
        format!("{probe}:1: module path: fix the violation or add '{probe}, attribute surprise.rs, task or reason'. See {GUIDE}")
    ]);
    trial("size", probe, &"// line\n".repeat(1501), &[
        format!("{probe}:1501: file over 1500 lines: fix the violation or add '{probe}, task or reason'. See {GUIDE}")
    ]);
    let violation = |file: &str, line: usize, target: &str| {
        format!("{file}:{line}: dependency direction: fix the violation or add '{file}, {target}, task or reason'. See {GUIDE}")
    };
    trial("alias", probe, "fn observe() { let _ = crate::headless::CLEAR; }\n",
        &[violation(probe, 1, "command::headless, CLEAR")]);
    trial("group", "model/t4_probe.rs", "use crate::{app::{Settings as M}, model::views};\n",
        &[violation("model/t4_probe.rs", 1, "app, Settings")]);
    trial("windows", "platform/t4_probe.rs", "#[cfg(windows)] use crate::ui::theme;\n",
        &[violation("platform/t4_probe.rs", 1, "ui, theme")]);

    let ui = "ui/mod.rs";
    let color = |line| violation(ui, line, "command::headless, CLEAR");
    let memory = |line| violation(ui, line, "command::bench_load, ProcessMemory");
    let import = || violation(ui, 1, "command, headless");
    trial("nested-block", ui, "fn t4_observe() {\n    use super::*;\n    { let _ = command::headless::CLEAR; }\n}", &[color(3)]);
    trial("chain", ui, "mod first { pub(crate) use crate::command::headless as screen; }\n\
        mod second { pub(crate) use super::first::screen as drawing; }\n\
        fn t4_observe() { let _ = self::second::drawing::CLEAR; }", &[import(), color(3)]);
    trial("type", ui, "type T4Memory = crate::bench_load::ProcessMemory;\n\
        fn t4_observe() { let _ = T4Memory::sample(); }", &[memory(1)]);
    trial("rename", ui, "use crate::headless as t4_screen;\n\
        fn t4_observe() { let _ = t4_screen::CLEAR; }", &[import(), color(2)]);
    trial("macro", ui, "fn t4_observe() { let _ = vec![crate::headless::CLEAR]; }", &[color(1)]);
    trial("qualified", ui, "mod t4_inline {\n    fn t4_observe() { let _ = <crate::command::bench_load::ProcessMemory>::sample(); }\n}",
        &[memory(2)]);
    trial("unknown", ui, "#[cfg(windows)]\nfn t4_observe() { let _ = t4_missing::CLEAR; }", &[
        format!("{ui}:2: dependency direction: cannot resolve 't4_missing::CLEAR'. See {GUIDE}")
    ]);
    trial("namespaces", ui, "use super::*;\nfn headless() {}\n\
        fn t4_observe() { headless(); let _: eframe::egui::Color32 = headless::CLEAR; }", &[color(3)]);

    let read_ui = |source: &str| fixture(ui, source);
    let directions = |ui: &str| {
        let result = read_ui(ui);
        assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);
        result.directions
    };
    let glob = "use super::*;\nfn t4_observe() { let _ = headless::CLEAR; }";
    trial("glob", ui, glob, &[color(2)]);
    assert!(directions(&format!("{glob}\nuse crate::model::headless;")).is_empty());
    assert!(directions(&format!("{glob}\nmod headless {{}}")).is_empty());

    let local = "fn t4_observe() {\n    use super::*; let _ = headless::CLEAR;\n}";
    let direct = "use super::*;\nfn t4_observe() { let _ = command::headless::CLEAR; }";
    let clear = |line| Findings::from([("ui/mod.rs, command::headless, CLEAR".into(), line)]);
    trial("block-glob", ui, local, &[color(2)]);
    trial("root-mod", ui, direct, &[color(2)]);
    assert_eq!(directions("fn f() { use super::*; { let _ = command::headless::CLEAR; } }"), clear(1));
    assert!(directions("fn f() { use super::*; use crate::model::headless; headless::CLEAR; }").is_empty());
    assert!(directions("fn f() { use super::*; headless::CLEAR; struct headless; }").is_empty());
    assert!(directions("use super::*; mod command {} fn f() { command::headless::CLEAR; }").is_empty());
    for value in ["const headless: u8 = 1;", "static headless: u8 = 1;", "let headless = 1;"] {
        trial(value, ui, &format!("use super::*; fn f() {{ {value} let _ = headless::CLEAR; }}"), &[color(1)]);
    }
    trial("value alias", ui, "use super::*; fn paint() {} use self::paint as headless;\n\
        fn f() { headless(); let _ = headless::CLEAR; }", &[color(2)]);
    trial("value through glob", ui, "mod local { pub fn headless() {} } use local::*; use super::*;\n\
        fn f() { headless(); let _ = headless::CLEAR; }", &[color(2)]);
    trial("intermediate module", ui, "mod inner { use crate::*; fn headless() {} }\n\
        fn f() { let _ = self::inner::headless::CLEAR; }", &[color(2)]);
    trial("generic call", ui, "use super::*; fn headless<T>() {}\n\
        fn f() { headless::<u8>(); headless::<crate::bench_load::ProcessMemory>(); }", &[memory(2)]);
    trial("generic value only", ui, "fn paint<T>() {} fn f() { paint::<u8>(); }", &[]);
    trial("returning glob", ui, "mod child { use super::*; pub struct Paint; }\n\
        pub use child::Paint; fn f(_: child::Paint) {}", &[]);
    trial("local module", ui, "use super::*; mod headless { pub const CLEAR: u8 = 0; }\n\
        fn f() { let _ = headless::CLEAR; }", &[]);
    trial("local type", ui, "use super::*; struct headless; impl headless { const CLEAR: u8 = 0; }\n\
        fn f() { let _ = headless::CLEAR; }", &[]);
    let bad = |ui: &str| {
        let result = read_ui(ui);
        assert_eq!(result.unresolved.len(), 1, "{:?}", result.unresolved);
        result.unresolved[0].clone()
    };
    assert!(bad("fn f() { { use super::*; headless::CLEAR; }\nheadless::CLEAR; }")
        .contains("ui/mod.rs:2: dependency direction: cannot resolve 'headless::CLEAR'"));
    assert!(bad("fn f() { use super::*; }\nfn g() { command::headless::CLEAR; }").contains("ui/mod.rs:2:"));
    assert!(bad("#[cfg(windows)]\nfn f() { missing::x(); }").contains("missing::x"));
    assert!(bad("use crate::model::unknown::*;").contains("crate::model::unknown::*"));
    assert!(bad("use std::collections::*;").contains("std::collections::*"));
    assert!(bad("use crate::model::{};").contains("unsupported use"));
    assert!(bad("use unknown::Item;").contains("unknown::Item"));
    assert!(bad("use self::unknown;").contains("self::unknown"));
    assert!(bad("use crate::missing::Item;").contains("crate::missing::Item"));
    assert!(bad("use self::cycle as cycle;").contains("self::cycle"));
    assert!(bad("fn paint() {} fn f() { paint::CLEAR; }").contains("cannot resolve 'paint::CLEAR'"));
    assert!(bad("mod a { fn paint() {} } fn f() { a::paint::CLEAR; }").contains("cannot resolve 'a::paint::CLEAR'"));
    assert!(directions("fn f<T: Default>() { T::default(); Vec::new(); std::mem::drop(0); eframe::run(); }").is_empty());

    assert!(directions("impl<K, M> X<K, M> where K: Copy, M: Default { fn f() { M::default(); } }").is_empty());
    assert!(bad("fn f<M>() { M::default(); }\nfn g() { M::default(); }").contains("ui/mod.rs:2:"));
    assert!(bad("mod a { mod x {} } mod b { mod x {} } use a::*; use b::*; fn f() { x::run(); }").contains("x::run"));
    assert!(directions("enum E { A, B } use E::*; fn f() { A::run(); }").is_empty());
    assert_eq!(directions("fn f() { headless::CLEAR; use super::*; }"), clear(1));
    assert_eq!(directions("use super::{self as root, *}; fn f() { root::command::headless::CLEAR; }"), clear(1));

    let helper = "#[cfg(test)]\nfn t4_helper<A, B>() { let _ = crate::headless::CLEAR; }";
    trial("test_generic", ui, helper, &[]);
    assert_eq!(
        directions(&format!("{helper}\nfn product() {{ let _ = crate::headless::CLEAR; }}")),
        Findings::from([("ui/mod.rs, command::headless, CLEAR".into(), 3)]),
    );
}

const PATHS: (usize, &str) = (line!() as usize + 1, "\
");

const SIZES: (usize, &str) = (line!() as usize + 1, "\
anatomy/probe.rs, anatomy command and measurements
app/edit/integration_tests.rs, editor integration tests
app/input/hotkeys.rs, keyboard and keypad handling
storage/ssh.rs, remote workspace and transfers");

const DIRECTIONS: (usize, &str) = (line!() as usize + 1, "\
anatomy/probe.rs, app, TakViewerApp, flag-only anatomy probe
anatomy/probe.rs, app::TakViewerApp, build, flag-only anatomy probe
anatomy/probe.rs, command::check, diagnostic_output_dir, flag-only anatomy probe
anatomy/probe.rs, pictures::shot, save_png, flag-only anatomy probe
anatomy/probe.rs, pictures::soft_render, paint, flag-only anatomy probe
anatomy/probe.rs, pictures::soft_render::Textures, default, flag-only anatomy probe
app/bench.rs, command::headless, BENCH_SELECT, benchmark selection switch
app/edit/bench.rs, command::bench_load::ProcessMemory, sample, flag-only edit benchmark
app/edit/bench.rs, command::headless, CLEAR, flag-only edit benchmark
app/edit/bench.rs, command::headless, frame_input, flag-only edit benchmark
app/history/action_log_demo.rs, command, headless, flag-only action log demo
app/history/action_log_demo.rs, command::headless, CLEAR, flag-only action log demo
app/history/action_log_demo.rs, command::headless, frame_input, flag-only action log demo
app/layout/window_launch.rs, command::window, StartupFile, window startup options
app/layout/window_launch.rs, command::window, StartupView, window startup options
app/layout/window_launch.rs, command::window, overlay_slots, window startup options
app/mod.rs, command, window, window startup options
app/mod.rs, command::window, StartupTab, window startup options
app/overlay/mod.rs, command::window, overlay_slots, window startup options
app/pictures.rs, command::window, select_markers, window startup options
app/ssh.rs, command::ssh_probe, Probe, flag-only SSH probe
app/ssh.rs, command::ssh_probe, State, flag-only SSH probe
model/graph_cells.rs, ui::graph::float, LaneSet, graph state on the view
model/graph_cells.rs, ui::graph::float::LaneSet, default, graph state on the view
model/graph_cells.rs, ui::graph::float::LaneSet, first, graph state on the view
model/graph_cells.rs, ui::graph::float::LaneSet, only, graph state on the view
model/graph_cells.rs, ui::graph::tracks, Layout, graph state on the view
model/graph_cells.rs, ui::graph::tracks::Layout, Channels, graph state on the view
model/graph_cells.rs, ui::graph::tracks::Layout, Combined, graph state on the view
model/graph_cells.rs, ui::graph::tracks::Layout, Tracks, graph state on the view
model/marker_order.rs, app::settings, Settings, saved app settings
model/marker_order.rs, ui::labeling, LabelGroup, ranks the label rows of the pane
model/marker_order.rs, ui::labeling, LabelRow, ranks the label rows of the pane
model/views.rs, ui, panels, list state on the view
model/views.rs, ui::graph::cells, State, graph state on the view
model/views.rs, ui::graph::conveniences, State, graph state on the view
model/views.rs, ui::graph::lanes, LaneCache, graph state on the view
model/views.rs, ui::graph::lanes, PlateCache, graph state on the view
model/views.rs, ui::graph::lanes::LaneCache, default, graph state on the view
model/views.rs, ui::graph::lanes::PlateCache, default, graph state on the view
model/views.rs, ui::graph::tracks, State, graph state on the view
model/views.rs, ui::panels, LabelsState, list state on the view
model/views.rs, ui::panels, fold_indices, list state on the view
model/views.rs, ui::panels, fold_keys, list state on the view
model/views.rs, ui::panels::FoldKey, group, list state on the view
model/views.rs, ui::panels::LabelsState, default, list state on the view
model/views.rs, ui::playback, HeatCache, playback bar state on the view
model/views.rs, ui::playback::HeatCache, default, playback bar state on the view
model/views/load.rs, command::headless, BENCH_TRACE, benchmark trace switch
model/views/load.rs, ui::graph::lanes, SpanCache, graph state on the view
model/views/load.rs, ui::playback, BlockCache, playback bar state on the view
model/views/selection.rs, ui::panels, LinkedLabelPick, list state on the view
model/views/selection.rs, ui::panels, ListSelectionState, list state on the view
model/views/selection.rs, ui::panels::LinkedLabelPick, default, list state on the view
pictures/shot_output.rs, app::settings, Settings, saved app settings
platform/desktop_drop.rs, storage::workspace, is_take_file, file drop target
platform/desktop_drop.rs, storage::workspace, resolve_path, file drop target
platform/desktop_drop.rs, ui, dock, file drop target
platform/desktop_drop.rs, ui::dock, DropZone, file drop target
platform/desktop_drop.rs, ui::dock, drop_zone, file drop target
platform/update.rs, app::history::action_log, ui_action, T13
storage/ssh.rs, command::ssh_timeline, Timeline, SSH timing shared with probe
storage/ssh.rs, ui::explorer::menu, Command, menu command kept with its server answer");
