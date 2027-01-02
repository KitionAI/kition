// Copied from kition-sdk crates/kition-office-core/src/math/latex.rs by scripts/sync-kit-host.mjs; change it there, not here.
//! LaTeX ↔ math tree (Word's LaTeX equation input and conversion).
//!
//! Input covers the commands people type in equations: `\frac`, `\sqrt[n]{}`, scripts, big
//! operators with limits, `\left…\middle…\right`, lines parted by `\\`, matrix, `array` and
//! `cases`/`aligned` environments, accents, `\overbrace`/`\underbrace`,
//! `\text`/`\mathrm`/`\mathbf`/`\mathbb`…, function names, spacing and every named symbol in
//! [`crate::math::symbols`]. Unknown commands stay as text, and [`read_latex`] names them.
//!
//! What [`to_latex`] writes reads back as the same formula, but for what LaTeX has no word for or this
//! reader none yet: a run's size, colour, font and manual break, a skewed or linear fraction (signs
//! with `/`), which sides and lines a border box has, a box without a look, and a phantom that only
//! takes no room. A stretched sign or an accent without a command of its own is written as a sign over or
//! under the other. A `^` among the signs of a run reads as the script it makes, and a `~` as `∼`.

use crate::math::linear::{FUNCTION_NAMES, is_combining, map_args};
use crate::math::symbols::{name_of, symbol};
use crate::math::{Arg, ColJc, FracKind, MAX_DEPTH, MClass, MNode, MRun, MScr, MSty, ScriptKind, is_nary_char, math_class, merge_runs};

/// As much of a text is read, in characters.
const MAX_CHARS: usize = 20_000;
/// The most parts of a text that are named as not understood.
const MAX_NOTES: usize = 100;
/// How often a formula nests by more than its groups: a script on a script, an operator in the operand of one.
const MAX_CHAINED: usize = 256;
/// The most columns a matrix is given an alignment for (Word's own limit).
const MAX_COLUMNS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Cmd(String),
    /// What stands in the braces of a command that takes words (`\text`).
    Words(String),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Row,
    Ch(char),
}

/// The token as it is written.
fn source(t: &Tok) -> String {
    match t {
        Tok::Cmd(c) => format!("\\{c}"),
        Tok::Words(w) => w.clone(),
        Tok::Open => "{".into(),
        Tok::Close => "}".into(),
        Tok::Sup => "^".into(),
        Tok::Sub => "_".into(),
        Tok::Amp => "&".into(),
        Tok::Row => "\\\\".into(),
        Tok::Ch(c) => c.to_string(),
    }
}

/// A token that ends a sequence: what holds the sequence takes it.
fn ends(t: &Tok) -> bool {
    match t {
        Tok::Close | Tok::Amp | Tok::Row => true,
        Tok::Cmd(c) => matches!(c.as_str(), "right" | "middle" | "end"),
        _ => false,
    }
}

/// An old command that says something of all that follows in its group, or of all before it too.
fn is_switch(t: &Tok) -> bool {
    matches!(t, Tok::Cmd(c) if matches!(c.as_str(), "rm" | "bf" | "over" | "atop"))
}

/// The style of the words a command takes, for the commands that take words.
fn words_style(command: &str) -> Option<MSty> {
    Some(match command {
        "text" | "textrm" | "mbox" | "textnormal" => MSty::Plain,
        "textbf" => MSty::Bold,
        "textit" => MSty::Italic,
        _ => return None,
    })
}

/// The characters a spacing command stands for, in a formula and in its words.
fn spacing(command: &str) -> Option<&'static str> {
    Some(match command {
        "," | "thinspace" => "\u{2009}",
        ":" | ">" | "medspace" => "\u{205F}",
        ";" | "thickspace" => "\u{2005}",
        "!" | "negthinspace" => "",
        " " | "space" => " ",
        "qquad" => "\u{2003}\u{2003}",
        _ => return None,
    })
}

fn tokenize(s: &str, unread: &mut Vec<String>) -> Vec<Tok> {
    let cs: Vec<char> = s.chars().take(MAX_CHARS).collect();
    let rest: String = s.chars().skip(MAX_CHARS).take(20).collect();
    if !rest.is_empty() {
        note(unread, rest);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = cs.get(i) {
        i += 1;
        match c {
            '\\' => {
                let name = letters(&cs, i);
                i += name.len();
                if name.is_empty() {
                    let sign = cs.get(i);
                    i += 1;
                    match sign {
                        Some('\\') => {
                            out.push(Tok::Row);
                            i += row_gap(&cs, i);
                        }
                        // It draws closer what stands beside it, and nothing stands between them.
                        Some('!') => {}
                        Some(c) => out.push(Tok::Cmd(c.to_string())),
                        None => note(unread, "\\"),
                    }
                    continue;
                }
                if name == "negthinspace" {
                    continue;
                }
                let words = words_style(&name).and_then(|_| words(&cs, &mut i, unread));
                out.push(Tok::Cmd(name));
                out.extend(words.map(Tok::Words));
            }
            '{' => out.push(Tok::Open),
            '}' => out.push(Tok::Close),
            '^' => out.push(Tok::Sup),
            '_' => out.push(Tok::Sub),
            '&' => out.push(Tok::Amp),
            ' ' | '\t' | '\n' | '\r' => {}
            '~' => out.push(Tok::Ch('\u{A0}')),
            c => {
                // It starts a comment in LaTeX. Who types one means the sign, so the text stays and is named.
                if c == '%' {
                    note(unread, "%");
                }
                out.push(Tok::Ch(c));
            }
        }
    }
    out
}

/// How many characters at `at`, behind `\\`, only say how far the next line is: `*`, and a length in brackets
/// (`[2pt]`).
fn row_gap(cs: &[char], at: usize) -> usize {
    let star = usize::from(cs.get(at) == Some(&'*'));
    let open = star + blanks(cs, at + star).len();
    if cs.get(at + open) != Some(&'[') {
        return star;
    }
    let inside: Vec<char> = cs.iter().skip(at + open + 1).take(20).take_while(|c| **c != ']').copied().collect();
    let close = open + 1 + inside.len();
    let length: String = inside.into_iter().filter(|c| !c.is_ascii_whitespace()).collect();
    let is_length = length.split_at_checked(length.len().saturating_sub(2)).is_some_and(|(number, unit)| {
        let units = ["pt", "mm", "cm", "in", "ex", "em", "bp", "pc", "dd", "cc", "sp", "mu"];
        number.parse::<f32>().is_ok() && units.contains(&unit)
    });
    if is_length && cs.get(at + close) == Some(&']') { close + 1 } else { star }
}

/// The ASCII letters at `at`: a command's name.
fn letters(cs: &[char], at: usize) -> String {
    cs.iter().skip(at).take_while(|c| c.is_ascii_alphabetic()).collect()
}

/// The blanks at `at`.
fn blanks(cs: &[char], at: usize) -> String {
    cs.iter().skip(at).take_while(|c| c.is_ascii_whitespace()).collect()
}

/// The words in the braces at `*i`, which moves behind them: blanks count here, where a formula drops its
/// own. Nothing when no brace opens there.
fn words(cs: &[char], i: &mut usize, unread: &mut Vec<String>) -> Option<String> {
    let mut at = *i + blanks(cs, *i).len();
    if cs.get(at) != Some(&'{') {
        return None;
    }
    at += 1;
    let mut out = String::new();
    // Braces among the words hold some of them together, and are not seen.
    let mut level = 1usize;
    while level > 0 {
        let Some(&c) = cs.get(at) else {
            note(unread, "{");
            break;
        };
        match c {
            '{' => level += 1,
            '}' => level -= 1,
            '~' => out.push('\u{A0}'),
            // A formula among the words, and a comment.
            '$' | '%' => {
                out.push(c);
                note(unread, c);
            }
            '\\' => {
                let name = letters(cs, at + 1);
                if name.is_empty() {
                    at += 1;
                    match cs.get(at) {
                        Some('\\') => out.push('\n'),
                        Some(c) => match spacing(&c.to_string()) {
                            Some(space) => out.push_str(space),
                            None => out.push(*c),
                        },
                        None => note(unread, "\\"),
                    }
                } else {
                    at += name.len();
                    let sign = match name.as_str() {
                        "textbackslash" => Some("\\".to_string()),
                        "textasciitilde" => Some("~".to_string()),
                        "textasciicircum" => Some("^".to_string()),
                        name => spacing(name).map(str::to_string).or_else(|| symbol(name).map(String::from)),
                    };
                    match sign {
                        Some(sign) => {
                            out.push_str(&sign);
                            // The blanks after a name only end it.
                            at += blanks(cs, at + 1).len();
                        }
                        None => {
                            let unknown = format!("\\{name}");
                            out.push_str(&unknown);
                            note(unread, unknown);
                        }
                    }
                }
            }
            c if c.is_ascii_whitespace() => {
                // The end of a line is one blank, with the blanks around it.
                let blanks = blanks(cs, at);
                out.push_str(if blanks.contains(['\n', '\r']) { " " } else { &blanks });
                at += blanks.len() - 1;
            }
            c => out.push(c),
        }
        at += 1;
    }
    *i = at;
    Some(out)
}

/// Names what was not understood, once, and not without end.
fn note(unread: &mut Vec<String>, what: impl Into<String>) {
    let what = what.into();
    if unread.len() < MAX_NOTES && !unread.contains(&what) {
        unread.push(what);
    }
}

/// A formula read from LaTeX ([`read_latex`]).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LatexRead {
    pub nodes: Arg,
    /// What `nodes` has not as the text means it, each as it is written: a command or an environment that
    /// is not known, a sign out of place, a brace or a `\left` that nothing closes, `{}` for an argument
    /// that is not there, the first characters of what is left of a text too long, and where one is nested too
    /// deep. Empty when all of it was understood. What only says how large something is, or how far from the
    /// next, has no place in `nodes` and is not named: `\displaystyle`, `\dfrac`, `\big`, `\!`, `\\[2pt]`.
    pub unread: Vec<String>,
}

/// Parse LaTeX math into nodes. Never fails; [`read_latex`] also says what was not understood.
pub fn parse_latex(s: &str) -> Arg {
    read_latex(s).nodes
}

/// The nodes of LaTeX math, and what of it was not understood.
pub fn read_latex(s: &str) -> LatexRead {
    let mut unread = Vec::new();
    let t = tokenize(s, &mut unread);
    let mut p = Lp { t, i: 0, depth: 0, chained: 0, unread };
    let mut out = p.lines();
    // A stray `}`, `\right`, `\middle` or `\end`.
    while let Some(t) = p.peek().map(source) {
        p.note(t);
        p.i += 1;
        out.extend(p.lines());
    }
    let out = merge_runs(out);
    let numbered = out.iter().any(|n| matches!(n, MNode::Run(r) if !r.lit && !r.nor && r.text.contains('#')));
    LatexRead { nodes: if numbered { vec![MNode::EqArr { rows: vec![out] }] } else { out }, unread: p.unread }
}

fn run(t: &str) -> MNode {
    MNode::Run(MRun::new(t))
}

struct Lp {
    t: Vec<Tok>,
    i: usize,
    depth: usize,
    /// What `MAX_CHAINED` counts.
    chained: usize,
    unread: Vec<String>,
}

impl Lp {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }

    /// Whether the next token is the command `name`.
    fn at_command(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Tok::Cmd(c)) if c == name)
    }

    fn note(&mut self, what: impl Into<String>) {
        note(&mut self.unread, what);
    }

    /// Nested deeper than is read: nothing more is.
    fn stop(&mut self) -> Arg {
        if let Some(t) = self.peek().map(source) {
            self.note(t);
        }
        self.i = self.t.len();
        Vec::new()
    }

    /// Lines up to what ends a group, `\left…\right` or the text: rows when `\\` parts them, aligned at `&`.
    fn lines(&mut self) -> Arg {
        let mut rows = vec![self.seq()];
        let mut aligned = false;
        loop {
            match self.peek() {
                Some(Tok::Amp) => {
                    aligned = true;
                    if let Some(row) = rows.last_mut() {
                        row.push(run("&"));
                    }
                }
                Some(Tok::Row) => rows.push(Vec::new()),
                _ => break,
            }
            self.i += 1;
            let more = self.seq();
            if let Some(row) = rows.last_mut() {
                row.extend(more);
            }
        }
        // `\\` at the end starts no line.
        if rows.len() > 1 && rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        if rows.len() > 1 {
            return vec![MNode::EqArr { rows: rows.into_iter().map(merge_runs).collect() }];
        }
        if aligned {
            self.note("&");
        }
        merge_runs(rows.pop().unwrap_or_default())
    }

    /// A sequence up to what ends it (`ends`).
    fn seq(&mut self) -> Arg {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.depth -= 1;
            return self.stop();
        }
        let mut out: Arg = Vec::new();
        // What a script after it stands at: the nodes of the last atom, and whether braces hold them together.
        let (mut last, mut braced) = (0, false);
        // The scripts it has there already, the one below and the one above.
        let mut has = (false, false);
        // Whether an empty group stands before the next token.
        let mut apart = false;
        // The big operators whose operand stands in braces.
        let mut given = Vec::new();
        // The letters an old font switch sets, up to the end of the group (`{\bf a b}`).
        let mut font = None;
        // What stands above `\over`.
        let mut over = None;
        while let Some(tok) = self.peek().cloned().filter(|t| !ends(t)) {
            let after_empty = std::mem::take(&mut apart);
            match tok {
                Tok::Sup | Tok::Sub => {
                    let sup = tok == Tok::Sup;
                    if !after_empty && if sup { has.1 } else { has.0 } {
                        // A second one at the same place (`x^a^b`) is none of LaTeX: it stands at all before it.
                        self.note(source(&tok));
                    }
                    let s = self.script_arg(font);
                    // The other one of a pair after an empty group.
                    let other = if sup { Tok::Sub } else { Tok::Sup };
                    let pair = (after_empty && self.peek() == Some(&other)).then(|| self.script_arg(font));
                    let atom_braced = self.peek() == Some(&Tok::Open);
                    let atom = if pair.is_some() && !self.peek().is_some_and(is_switch) { in_font(self.atom(), font) } else { Vec::new() };
                    let before = !atom.is_empty() && (atom_braced || !atom.first().is_some_and(stops));
                    if before && let Some(pair) = pair {
                        // They stand before the atom after them (`{}_a^b X`).
                        let (sub, sup) = if sup { (pair, s) } else { (s, pair) };
                        out.push(MNode::Script { kind: ScriptKind::Pre, base: atom, sub, sup });
                        (last, braced, has) = (1, false, (false, false));
                        continue;
                    }
                    // A big operator waits for its operand: that begins here (`\sum_k {}_nC_k`).
                    let begins = after_empty && matches!(out.last(), Some(MNode::Nary { e, .. }) if e.is_empty());
                    let both = pair.is_some();
                    has = if after_empty { (!sup || both, sup || both) } else { (has.0 || !sup, has.1 || sup) };
                    let base = if begins { Vec::new() } else { out.split_off(out.len().saturating_sub(last)) };
                    let mut made = self.scripted(base, braced || begins, sup, s);
                    if let Some(pair) = pair {
                        made = self.scripted(made, false, !sup, pair);
                    }
                    out.extend(made);
                    (last, braced) = (1, false);
                    if !atom.is_empty() {
                        (last, braced, has) = (atom.len(), atom_braced, (false, false));
                        out.extend(atom);
                    }
                }
                Tok::Cmd(ref c) if matches!(c.as_str(), "displaystyle" | "textstyle") => self.i += 1,
                Tok::Cmd(ref c) if matches!(c.as_str(), "limits" | "nolimits") => {
                    self.i += 1;
                    match out.last_mut() {
                        Some(MNode::Nary { lim_loc, .. }) => {
                            *lim_loc = Some(if c == "limits" { crate::math::LimLoc::UndOvr } else { crate::math::LimLoc::SubSup });
                        }
                        _ => self.note(source(&tok)),
                    }
                }
                Tok::Cmd(ref c) if matches!(c.as_str(), "rm" | "bf") => {
                    self.i += 1;
                    font = Some(if c == "rm" { MSty::Plain } else { MSty::Bold });
                }
                Tok::Cmd(ref c) if matches!(c.as_str(), "over" | "atop") && over.is_none() => {
                    self.i += 1;
                    let num = self.operands(std::mem::take(&mut out), &std::mem::take(&mut given));
                    over = Some((if c == "over" { FracKind::Bar } else { FracKind::NoBar }, merge_runs(num)));
                    (last, braced, has) = (0, false, (false, false));
                }
                _ => {
                    let atom = in_font(self.atom(), font);
                    let scripted = matches!(self.peek(), Some(Tok::Sup | Tok::Sub));
                    let at = out.len().saturating_sub(1);
                    if tok == Tok::Open
                        && !scripted
                        && let Some(MNode::Nary { e, .. }) = out.last_mut()
                        && e.is_empty()
                        && !given.contains(&at)
                    {
                        *e = atom;
                        given.push(at);
                        (last, braced, has) = (1, false, (false, false));
                        continue;
                    }
                    if atom.is_empty() {
                        // A script after nothing is that of what stands before it (`R^a{}_b`), but for an
                        // operator without its operand.
                        apart = tok == Tok::Open;
                        continue;
                    }
                    (last, braced, has) = (atom.len(), tok == Tok::Open, (false, false));
                    out.extend(atom);
                }
            }
        }
        self.depth -= 1;
        let out = merge_runs(self.operands(out, &given));
        match over {
            Some((kind, num)) => vec![MNode::Frac { kind, num, den: out }],
            None => out,
        }
    }

    /// What stands at a `^` or `_`, which is taken.
    fn script_arg(&mut self, font: Option<MSty>) -> Arg {
        self.i += 1;
        in_font(self.arg(), font)
    }

    /// `base` with the script `s` ([`script`]); beside it where that nests too often.
    fn scripted(&mut self, mut base: Arg, braced: bool, sup: bool, s: Arg) -> Arg {
        let on_script = match base.as_slice() {
            [MNode::Script { kind, .. }] => !matches!((kind, sup), (ScriptKind::Sub, true) | (ScriptKind::Sup, false)),
            _ => false,
        };
        if !braced && on_script && !self.deeper(if sup { "^" } else { "_" }) {
            base.push(script(Vec::new(), true, sup, s));
            return base;
        }
        vec![script(base, braced, sup, s)]
    }

    /// Whether the formula may nest once more by what its groups do not count; `what` would.
    fn deeper(&mut self, what: &str) -> bool {
        self.chained += 1;
        if self.chained > MAX_CHAINED {
            self.note(what);
        }
        self.chained <= MAX_CHAINED
    }

    /// Big operators without an operand take the atoms after them up to what ends one (`stops`), but for
    /// those (`given`, by their place) whose operand stood in braces.
    fn operands(&mut self, a: Arg, given: &[usize]) -> Arg {
        // From the end, and so turned around: an operator finds what follows it done.
        let mut out: Arg = Vec::with_capacity(a.len());
        for (i, mut n) in a.into_iter().enumerate().rev() {
            if let MNode::Nary { e, .. } = &mut n
                && e.is_empty()
                && !given.contains(&i)
            {
                while let Some(next) = out.last() {
                    let chained = match next {
                        MNode::Nary { chr, .. } => Some(chr.to_string()),
                        _ => None,
                    };
                    if stops(next) || chained.is_some_and(|chr| !self.deeper(&chr)) {
                        break;
                    }
                    e.extend(out.pop());
                }
            }
            out.push(n);
        }
        out.reverse();
        out
    }

    /// A command argument: a `{group}` or one token.
    fn arg(&mut self) -> Arg {
        match self.peek() {
            Some(Tok::Open) => {
                self.i += 1;
                self.group()
            }
            Some(t) if !ends(t) && !matches!(t, Tok::Sup | Tok::Sub) => self.atom(),
            _ => {
                self.note("{}");
                Vec::new()
            }
        }
    }

    /// What is in a group whose brace was read, with the one that closes it.
    fn group(&mut self) -> Arg {
        let inner = self.lines();
        if self.peek() == Some(&Tok::Close) {
            self.i += 1;
        } else {
            self.note("{");
        }
        inner
    }

    /// The tokens up to `close`, which is taken; braces among them are in pairs.
    fn until(&mut self, close: &Tok) -> Vec<Tok> {
        let mut toks = Vec::new();
        let mut level = 0i32;
        while let Some(t) = self.peek().cloned() {
            self.i += 1;
            match t {
                ref t if level == 0 && t == close => return toks,
                Tok::Open => level += 1,
                Tok::Close => level -= 1,
                _ => {}
            }
            toks.push(t);
        }
        self.note(source(if *close == Tok::Close { &Tok::Open } else { &Tok::Ch('[') }));
        toks
    }

    /// `[optional]` argument.
    fn opt(&mut self) -> Option<Arg> {
        if self.peek() != Some(&Tok::Ch('[')) {
            return None;
        }
        self.i += 1;
        let t = self.until(&Tok::Ch(']'));
        let mut p = Lp { t, i: 0, depth: self.depth, chained: self.chained, unread: std::mem::take(&mut self.unread) };
        let inner = p.lines();
        (self.chained, self.unread) = (p.chained, p.unread);
        Some(inner)
    }

    /// The name of an environment, in its braces.
    fn name(&mut self) -> String {
        if self.peek() != Some(&Tok::Open) {
            return String::new();
        }
        self.i += 1;
        self.until(&Tok::Close).iter().map(source).collect()
    }

    /// An option of one letter of `letters`, in its brackets (`[t]`).
    fn choice(&mut self, letters: &str) -> Option<ColJc> {
        let Some([Tok::Ch('['), Tok::Ch(c), Tok::Ch(']')]) = self.t.get(self.i..self.i + 3) else { return None };
        let c = *c;
        if !letters.contains(c) {
            return None;
        }
        self.i += 3;
        column(c)
    }

    /// The columns an `array` names (`{l|cr}`); none when all are centred, as a matrix has them.
    fn columns(&mut self) -> Vec<ColJc> {
        if self.peek() != Some(&Tok::Open) {
            self.note("{}");
            return Vec::new();
        }
        self.i += 1;
        let t = self.until(&Tok::Close);
        let mut out = Vec::new();
        self.column_spec(&t, false, &mut out);
        if out.iter().all(|jc| *jc == ColJc::Center) {
            out.clear();
        }
        out
    }

    fn column_spec(&mut self, t: &[Tok], repeated: bool, out: &mut Vec<ColJc>) {
        let mut i = 0;
        while let Some(tok) = t.get(i).filter(|_| out.len() < MAX_COLUMNS) {
            i += 1;
            match tok {
                Tok::Ch(c @ ('l' | 'c' | 'r')) => out.extend(column(*c)),
                // A column of a width holds lines of words, which begin at its left.
                Tok::Ch('p' | 'm' | 'b') => {
                    taken(t, &mut i);
                    out.push(ColJc::Left);
                }
                Tok::Ch('*') if !repeated => {
                    let times: String = taken(t, &mut i).iter().map(source).collect();
                    let columns = taken(t, &mut i);
                    for _ in 0..times.parse().unwrap_or(0).min(MAX_COLUMNS) {
                        self.column_spec(columns, true, out);
                    }
                }
                // What stands between two columns, or before or after each cell of one.
                Tok::Ch('@' | '!' | '>' | '<') if taken(t, &mut i).is_empty() => {}
                // A rule, and all else: a matrix has no place for it.
                other => self.note(source(other)),
            }
        }
        out.truncate(MAX_COLUMNS);
    }

    /// A delimiter after `\left`, `\right`, `\middle`, `\big…`.
    fn delim(&mut self) -> Option<char> {
        let c = match self.peek() {
            Some(Tok::Ch('.')) => None,
            Some(Tok::Ch('<')) => Some('⟨'),
            Some(Tok::Ch('>')) => Some('⟩'),
            Some(Tok::Ch(c)) => Some(*c),
            Some(t @ Tok::Cmd(c)) if !ends(t) => match c.as_str() {
                "|" => Some('‖'),
                "{" | "}" | "%" | "$" | "#" | "&" | "_" => c.chars().next(),
                "backslash" => Some('\\'),
                name => {
                    let sign = symbol(name);
                    if sign.is_none() {
                        let unknown = source(t);
                        self.note(unknown);
                    }
                    sign
                }
            },
            _ => {
                self.note("{}");
                return None;
            }
        };
        self.i += 1;
        c
    }

    /// One token with what it takes; nothing where a sequence ends or a script stands.
    fn atom(&mut self) -> Arg {
        if self.depth > MAX_DEPTH {
            return self.stop();
        }
        let Some(t) = self.peek().cloned().filter(|t| !ends(t) && !matches!(t, Tok::Sup | Tok::Sub)) else { return Vec::new() };
        self.i += 1;
        self.depth += 1;
        let out = match t {
            Tok::Open => self.group(),
            Tok::Cmd(c) => self.command(&c),
            Tok::Ch(c) if is_nary_char(c) => vec![big_operator(c)],
            t => {
                // As it is, `#` numbers the equation here and has no meaning in LaTeX, and `$` ends one.
                if matches!(t, Tok::Ch('#' | '$')) {
                    self.note(source(&t));
                }
                vec![run(&source(&t))]
            }
        };
        self.depth -= 1;
        out
    }

    fn command(&mut self, c: &str) -> Arg {
        let one = |n: MNode| vec![n];
        if let Some(sty) = words_style(c) {
            let text = match self.peek() {
                Some(Tok::Words(w)) => w.clone(),
                Some(Tok::Ch(c)) => c.to_string(),
                _ => {
                    self.note("{}");
                    return Vec::new();
                }
            };
            self.i += 1;
            // A sign of the words neither numbers nor aligns the equation.
            let lit = text.contains(['#', '&']);
            return one(MNode::Run(MRun { text, nor: true, lit, sty: Some(sty), ..Default::default() }));
        }
        if let Some(space) = spacing(c) {
            return if space.is_empty() { Vec::new() } else { vec![run(space)] };
        }
        match c {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.arg();
                let den = self.arg();
                one(MNode::Frac { kind: FracKind::Bar, num, den })
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = self.arg();
                let den = self.arg();
                one(in_brackets(Some('('), Some(')'), MNode::Frac { kind: FracKind::NoBar, num, den }))
            }
            "genfrac" => {
                // The brackets around it, the width of its rule, its size, and the two parts.
                let (beg, end) = (self.bracket(), self.bracket());
                let width = crate::math::to_linear(&self.arg());
                let _ = self.arg();
                let num = self.arg();
                let den = self.arg();
                let digits: Vec<char> = width.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                let no_rule = !digits.is_empty() && digits.iter().all(|c| matches!(c, '0' | '.'));
                let frac = MNode::Frac { kind: if no_rule { FracKind::NoBar } else { FracKind::Bar }, num, den };
                one(if beg.is_none() && end.is_none() { frac } else { in_brackets(beg, end, frac) })
            }
            "sqrt" => {
                let deg = self.opt().unwrap_or_default();
                let e = self.arg();
                one(MNode::Rad { deg_hide: deg.is_empty(), deg, e })
            }
            "left" => {
                let beg = self.delim();
                let mut elems = vec![self.lines()];
                let mut sep = None;
                while self.at_command("middle") {
                    self.i += 1;
                    sep = self.delim().or(Some('|'));
                    elems.push(self.lines());
                }
                let end = if self.at_command("right") {
                    self.i += 1;
                    self.delim()
                } else {
                    self.note("\\left");
                    None
                };
                one(MNode::Delim { beg, end, sep, grow: true, shp_match: false, elems })
            }
            "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr" | "Biggr" | "big" | "Big" | "bigg" | "Bigg" => {
                self.delim().map(|d| vec![run(&d.to_string())]).unwrap_or_default()
            }
            "begin" => self.environment(),
            "operatorname" => {
                // With `*` its subscript goes underneath, as that of `\lim`.
                let limits = self.peek() == Some(&Tok::Ch('*'));
                if limits {
                    self.i += 1;
                }
                let name = restyle(self.arg(), Some(MSty::Plain), MScr::Roman);
                self.apply(name, limits)
            }
            "mathrm" | "rm" => restyle(self.arg(), Some(MSty::Plain), MScr::Roman),
            "mathbf" | "bf" => restyle(self.arg(), Some(MSty::Bold), MScr::Roman),
            "mathit" => restyle(self.arg(), Some(MSty::Italic), MScr::Roman),
            "boldsymbol" | "bm" => restyle(self.arg(), Some(MSty::BoldItalic), MScr::Roman),
            "mathbb" => restyle(self.arg(), None, MScr::DoubleStruck),
            "mathcal" | "mathscr" => restyle(self.arg(), None, MScr::Script),
            "mathfrak" => restyle(self.arg(), None, MScr::Fraktur),
            "mathsf" => restyle(self.arg(), None, MScr::SansSerif),
            "mathtt" => restyle(self.arg(), None, MScr::Monospace),
            "overline" => one(MNode::Bar { top: true, e: self.arg() }),
            "underline" => one(MNode::Bar { top: false, e: self.arg() }),
            "boxed" | "fbox" => one(MNode::BorderBox { hide: [false; 4], strike: [false; 4], e: self.arg() }),
            "phantom" => one(MNode::Phant { show: false, zero_wid: false, zero_asc: false, zero_desc: false, e: self.arg() }),
            "overbrace" | "underbrace" | "overparen" | "underparen" | "overbracket" | "underbracket" => {
                let top = c.starts_with("over");
                let chr = match c {
                    "overbrace" => '⏞',
                    "underbrace" => '⏟',
                    "overparen" => '⏜',
                    "underparen" => '⏝',
                    "overbracket" => '⎴',
                    _ => '⎵',
                };
                let e = self.arg();
                let g = MNode::GroupChr { chr, top, e };
                let want = if top { Tok::Sup } else { Tok::Sub };
                if self.peek() == Some(&want) {
                    self.i += 1;
                    let lim = self.arg();
                    one(MNode::Lim { upper: top, e: vec![g], lim })
                } else {
                    one(g)
                }
            }
            "stackrel" | "overset" => {
                let over = self.arg();
                let base = self.arg();
                one(MNode::Lim { upper: true, e: base, lim: over })
            }
            "underset" => {
                let under = self.arg();
                let base = self.arg();
                one(MNode::Lim { upper: false, e: base, lim: under })
            }
            "hat" | "widehat" | "tilde" | "widetilde" | "dot" | "ddot" | "dddot" | "check" | "breve" | "acute" | "grave" | "vec" | "bar"
            | "overrightarrow" | "overleftarrow" | "overleftrightarrow" | "mathring" => {
                let chr = match c {
                    "hat" | "widehat" => '\u{302}',
                    "tilde" | "widetilde" => '\u{303}',
                    "dot" => '\u{307}',
                    "ddot" => '\u{308}',
                    "dddot" => '\u{20DB}',
                    "check" => '\u{30C}',
                    "breve" => '\u{306}',
                    "acute" => '\u{301}',
                    "grave" => '\u{300}',
                    "bar" => '\u{305}',
                    "overleftarrow" => '\u{20D6}',
                    "overleftrightarrow" => '\u{20E1}',
                    "mathring" => '\u{30A}',
                    _ => '\u{20D7}',
                };
                one(MNode::Acc { chr, e: self.arg() })
            }
            "{" | "}" | "%" | "$" | "#" | "&" | "_" => {
                // Escaped characters (a literal `#` must not number the equation, nor `&` align it).
                let mut r = MRun::new(c);
                r.lit = matches!(c, "#" | "&");
                vec![MNode::Run(r)]
            }
            "|" => vec![run("‖")],
            "backslash" => vec![run("\\")],
            name if FUNCTION_NAMES.contains(&name) => self.apply(vec![MNode::Run(MRun::plain(name))], takes_limits(name)),
            name => match symbol(name) {
                Some(ch) if is_nary_char(ch) => one(big_operator(ch)),
                Some(ch) if is_combining(ch) => one(MNode::Acc { chr: ch, e: self.arg() }),
                Some(ch) => {
                    // The linear format builds with it; to LaTeX it is none of its commands, or out of place.
                    if is_linear_operator(name) && !matches!(name, "eqno" | "placeholder") {
                        self.note(format!("\\{name}"));
                    }
                    vec![run(&ch.to_string())]
                }
                None => {
                    let unknown = format!("\\{name}");
                    self.note(unknown.clone());
                    vec![run(&unknown)]
                }
            },
        }
    }

    /// A bracket in an argument of its own (`\genfrac`); nothing for none.
    fn bracket(&mut self) -> Option<char> {
        match self.arg().first() {
            Some(MNode::Run(r)) => r.text.chars().next().filter(|c| *c != '.'),
            _ => None,
        }
    }

    /// A function name with its scripts, applied to the next atom with its own. `limits`: a subscript of the
    /// name goes underneath.
    fn apply(&mut self, mut name: Arg, mut limits: bool) -> Arg {
        let mut bare = true;
        loop {
            match self.peek() {
                Some(Tok::Cmd(c)) if c == "limits" || c == "nolimits" => {
                    limits = c == "limits";
                    self.i += 1;
                }
                Some(t @ (Tok::Sup | Tok::Sub)) => {
                    let sup = *t == Tok::Sup;
                    self.i += 1;
                    let s = self.arg();
                    name =
                        if bare && limits && !sup { vec![MNode::Lim { upper: false, e: name, lim: s }] } else { self.scripted(name, bare, sup, s) };
                    bare = false;
                }
                _ => break,
            }
        }
        let braced = self.peek() == Some(&Tok::Open);
        let atom = self.atom();
        let nothing = braced && atom.is_empty();
        let mut e = self.with_scripts(atom, braced);
        if nothing && !e.is_empty() && !self.at_stop() {
            // The scripts of an empty group stand to the left of the atom after them (`\lim {}_nC_k`).
            let braced = self.peek() == Some(&Tok::Open);
            let atom = self.atom();
            match e.as_mut_slice() {
                [MNode::Script { kind, base, .. }] if *kind == ScriptKind::SubSup && base.is_empty() && !atom.is_empty() => {
                    (*kind, *base) = (ScriptKind::Pre, atom);
                    e = self.with_scripts(e, false);
                }
                _ => e.extend(self.with_scripts(atom, braced)),
            }
        }
        if e.is_empty() { name } else { vec![MNode::Func { name, e }] }
    }

    /// `atom` with the scripts that follow it.
    fn with_scripts(&mut self, mut atom: Arg, mut braced: bool) -> Arg {
        while let Some(t @ (Tok::Sup | Tok::Sub)) = self.peek().cloned() {
            self.i += 1;
            let s = self.arg();
            atom = self.scripted(atom, braced, t == Tok::Sup, s);
            braced = false;
        }
        atom
    }

    /// Whether the next token ends an operand: a sign that does (`is_stop`), or a switch.
    fn at_stop(&self) -> bool {
        self.peek().is_some_and(|t| match t {
            Tok::Ch(c) => is_stop(*c),
            Tok::Cmd(c) => is_switch(t) || symbol(c).is_some_and(is_stop),
            _ => false,
        })
    }

    fn environment(&mut self) -> Arg {
        let name = self.name();
        let env = name.trim_end_matches('*');
        let mut col_jc = Vec::new();
        // How every column of a `matrix*` is aligned.
        let mut every = None;
        match env {
            "array" => {
                self.choice("tbc");
                col_jc = self.columns();
            }
            // Where it stands on the line.
            "aligned" | "gathered" => {
                self.choice("tbc");
            }
            _ if env != name && env.ends_with("matrix") => every = self.choice("lcr"),
            // How many pairs of columns it has.
            "alignat" | "alignedat" => {
                self.choice("tbc");
                let _ = self.arg();
            }
            _ => {}
        }
        // Rows of `&`-separated cells up to `\end{…}`.
        let mut rows: Vec<Vec<Arg>> = vec![vec![self.seq()]];
        loop {
            match self.peek().cloned() {
                Some(Tok::Amp) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(Vec::new());
                    }
                }
                Some(Tok::Row) => rows.push(vec![Vec::new()]),
                Some(Tok::Cmd(k)) if k == "end" => {
                    self.i += 1;
                    let ended = self.name();
                    if ended != name {
                        self.note(format!("\\end{{{ended}}}"));
                    }
                    break;
                }
                Some(stray) => self.note(source(&stray)),
                None => {
                    self.note(format!("\\begin{{{name}}}"));
                    break;
                }
            }
            self.i += 1;
            let more = self.seq();
            if let Some(cell) = rows.last_mut().and_then(|row| row.last_mut()) {
                cell.extend(more);
            }
        }
        // `\\` at the end starts no row.
        if rows.len() > 1 && rows.last().is_some_and(|row| matches!(row.as_slice(), [cell] if cell.is_empty())) {
            rows.pop();
        }
        if let Some(jc @ (ColJc::Left | ColJc::Right)) = every {
            col_jc = vec![jc; rows.iter().map(Vec::len).max().unwrap_or(0).min(MAX_COLUMNS)];
        }
        let matrix = |rows| MNode::Matrix { rows, col_jc };
        let lines = |rows: Vec<Vec<Arg>>| MNode::EqArr { rows: rows.into_iter().map(join_cells).collect() };
        vec![match env {
            "matrix" | "smallmatrix" | "array" => matrix(rows),
            "pmatrix" => in_brackets(Some('('), Some(')'), matrix(rows)),
            "bmatrix" => in_brackets(Some('['), Some(']'), matrix(rows)),
            "Bmatrix" => in_brackets(Some('{'), Some('}'), matrix(rows)),
            "vmatrix" => in_brackets(Some('|'), Some('|'), matrix(rows)),
            "Vmatrix" => in_brackets(Some('‖'), Some('‖'), matrix(rows)),
            "cases" | "dcases" => in_brackets(Some('{'), None, lines(rows)),
            "rcases" => in_brackets(None, Some('}'), lines(rows)),
            _ => {
                if !matches!(env, "aligned" | "align" | "alignedat" | "alignat" | "gathered" | "gather" | "split" | "equation") {
                    self.note(format!("\\begin{{{name}}}"));
                }
                lines(rows)
            }
        }]
    }
}

/// The alignment a letter stands for.
fn column(c: char) -> Option<ColJc> {
    Some(match c {
        'l' => ColJc::Left,
        'c' => ColJc::Center,
        'r' => ColJc::Right,
        _ => return None,
    })
}

/// The tokens of the group at `*i`, or the one token there.
fn taken<'a>(t: &'a [Tok], i: &mut usize) -> &'a [Tok] {
    let start = *i;
    let mut level = 0usize;
    while let Some(tok) = t.get(*i) {
        *i += 1;
        match tok {
            Tok::Open => level += 1,
            Tok::Close => level = level.saturating_sub(1),
            _ => {}
        }
        if level == 0 {
            break;
        }
    }
    match t.get(start..*i).unwrap_or(&[]) {
        [Tok::Open, inner @ .., Tok::Close] => inner,
        one => one,
    }
}

/// Function names whose subscript goes underneath.
fn takes_limits(name: &str) -> bool {
    matches!(name, "lim" | "liminf" | "limsup" | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "Pr")
}

/// A big operator before its limits and its operand are read.
fn big_operator(chr: char) -> MNode {
    MNode::Nary { chr, lim_loc: None, grow: false, sub_hide: true, sup_hide: true, sub: Vec::new(), sup: Vec::new(), e: Vec::new() }
}

fn in_brackets(beg: Option<char>, end: Option<char>, inner: MNode) -> MNode {
    MNode::Delim { beg, end, sep: None, grow: true, shp_match: false, elems: vec![vec![inner]] }
}

/// Cells of an aligned row joined with `&` alignment marks.
fn join_cells(cells: Vec<Arg>) -> Arg {
    let mut out = Vec::new();
    for (i, c) in cells.into_iter().enumerate() {
        if i > 0 {
            out.push(run("&"));
        }
        out.extend(c);
    }
    merge_runs(out)
}

/// `base` with the script `s`. A script it has already is the other one of a pair, and a big operator takes it
/// as a limit, but not out of braces (`braced`).
fn script(mut base: Arg, braced: bool, sup: bool, s: Arg) -> MNode {
    if !braced
        && base.len() == 1
        && let Some(only) = base.pop()
    {
        match only {
            MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide, sub, sup: sp, e } if e.is_empty() && if sup { sup_hide } else { sub_hide } => {
                return if sup {
                    MNode::Nary { chr, lim_loc, grow, sub_hide, sup_hide: false, sub, sup: s, e }
                } else {
                    MNode::Nary { chr, lim_loc, grow, sub_hide: false, sup_hide, sub: s, sup: sp, e }
                };
            }
            MNode::Script { kind: ScriptKind::Sub, base, sub, .. } if sup => return MNode::Script { kind: ScriptKind::SubSup, base, sub, sup: s },
            MNode::Script { kind: ScriptKind::Sup, base, sup: sp, .. } if !sup => {
                return MNode::Script { kind: ScriptKind::SubSup, base, sub: s, sup: sp };
            }
            other => base.push(other),
        }
    }
    if sup {
        MNode::Script { kind: ScriptKind::Sup, base, sub: Vec::new(), sup: s }
    } else {
        MNode::Script { kind: ScriptKind::Sub, base, sub: s, sup: Vec::new() }
    }
}

/// Whether a big operator's operand ends before `n`: at a relation, a binary operator, a comma or `&`.
fn stops(n: &MNode) -> bool {
    matches!(n, MNode::Run(r) if r.text.chars().next().is_some_and(is_stop))
}

fn is_stop(c: char) -> bool {
    matches!(math_class(c), MClass::Rel | MClass::Bin | MClass::Punct) || c == '&'
}

/// `a` with the letters an old font switch sets.
fn in_font(a: Arg, font: Option<MSty>) -> Arg {
    if font.is_some() { restyle(a, font, MScr::Roman) } else { a }
}

/// Set a style on every run inside that has none of its own.
fn restyle(a: Arg, sty: Option<MSty>, scr: MScr) -> Arg {
    a.into_iter()
        .map(|n| match n {
            MNode::Run(mut r) if !r.nor && r.sty.is_none() => {
                let bold = matches!(sty, Some(MSty::Bold | MSty::BoldItalic));
                if r.scr == MScr::Roman {
                    (r.sty, r.scr) = (sty, scr);
                } else if bold {
                    r.sty = sty;
                }
                MNode::Run(r)
            }
            other => map_args(other, &|a| restyle(a, sty, scr)),
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Out.

/// The equation as LaTeX, which [`parse_latex`] reads back. Braces stand where they say something: around
/// the arguments of a command, and around more than one sign elsewhere (`c^2`, `c^{n+1}`).
pub fn to_latex(nodes: &[MNode]) -> String {
    let mut s = String::new();
    arg(nodes, None, &mut s, 0);
    s.trim().to_string()
}

/// `a` as a sequence; `next` is what follows its last node there.
fn arg(a: &[MNode], next: Option<&MNode>, s: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    for (i, n) in a.iter().enumerate() {
        // Without braces of its own a script of nothing would be that of what stands before it, and a pair
        // that of what stands after.
        let pair = matches!(n, MNode::Script { kind: ScriptKind::SubSup, .. });
        if is_script_of_nothing(n) && (i > 0 || pair && a.len() > 1) {
            braced(std::slice::from_ref(n), s, depth);
        } else {
            node(n, a.get(i + 1).or(next), s, depth + 1);
        }
    }
}

fn is_script_of_nothing(n: &MNode) -> bool {
    matches!(n, MNode::Script { kind, base, .. } if *kind != ScriptKind::Pre && base.is_empty())
}

fn braced(a: &[MNode], s: &mut String, depth: usize) {
    s.push('{');
    arg(a, None, s, depth);
    s.push('}');
}

/// `a` where one sign needs no braces: a script, what has one, the operand of a function.
fn operand(a: &[MNode], s: &mut String, depth: usize) {
    if is_one_sign(a) { arg(a, None, s, depth) } else { braced(a, s, depth) }
}

fn is_one_sign(a: &[MNode]) -> bool {
    let [MNode::Run(r)] = a else { return false };
    let mut signs = r.text.chars();
    let (Some(c), None) = (signs.next(), signs.next()) else { return false };
    let plain = !r.nor && r.scr == MScr::Roman && (r.sty.is_none() || (r.sty == Some(MSty::Plain) && !c.is_alphabetic()));
    // `'` is a script itself.
    plain && !matches!(c, '^' | '\'') && !c.is_whitespace() && !is_nary_char(c) && !is_combining(c)
}

/// The command for a sign, where it has one that reads back as the sign.
fn sign_name(c: char) -> Option<&'static str> {
    name_of(c).filter(|n| !is_combining(c) && !is_linear_operator(n))
}

/// The names of what the linear format builds structures with. LaTeX has other commands for them, if any.
fn is_linear_operator(name: &str) -> bool {
    matches!(
        name,
        "sqrt"
            | "cbrt"
            | "qdrt"
            | "matrix"
            | "eqarray"
            | "above"
            | "below"
            | "of"
            | "naryand"
            | "funcapply"
            | "box"
            | "rect"
            | "overbar"
            | "underbar"
            | "phantom"
            | "overbrace"
            | "underbrace"
            | "overparen"
            | "underparen"
            | "atop"
            | "over"
            | "ldiv"
            | "sdiv"
            | "begin"
            | "end"
            | "left"
            | "right"
            | "eqno"
            | "placeholder"
    )
}

fn chars(text: &str, s: &mut String) {
    for c in text.chars() {
        match c {
            '{' | '}' | '%' | '$' | '#' | '&' | '_' => {
                s.push('\\');
                s.push(c);
            }
            '\\' => s.push_str("\\backslash "),
            '~' => s.push_str("\\sim "),
            ' ' => s.push_str("\\space "),
            '\u{A0}' => s.push('~'),
            '\u{2009}' => s.push_str("\\,"),
            '\u{205F}' => s.push_str("\\:"),
            '\u{2005}' => s.push_str("\\;"),
            '−' => s.push('-'),
            c => command_or(sign_name(c).filter(|_| !c.is_ascii()), c, s),
        }
    }
}

/// The command `name`, and the blank that ends it; without one `c` itself.
fn command_or(name: Option<&str>, c: char, s: &mut String) {
    match name {
        Some(n) => {
            s.push('\\');
            s.push_str(n);
            s.push(' ');
        }
        None => s.push(c),
    }
}

/// The words of a run that is no mathematics, as they stand in `\text{…}`.
fn words_tex(text: &str, s: &mut String) {
    for c in text.chars() {
        match c {
            '{' | '}' | '%' | '$' | '#' | '&' | '_' => {
                s.push('\\');
                s.push(c);
            }
            '\\' => s.push_str("\\textbackslash{}"),
            '~' => s.push_str("\\textasciitilde{}"),
            '^' => s.push_str("\\textasciicircum{}"),
            '\n' => s.push_str("\\\\"),
            c => s.push(c),
        }
    }
}

fn delim_tex(c: Option<char>, s: &mut String) {
    match c {
        None => s.push('.'),
        Some('‖') => s.push_str("\\|"),
        Some('\\') => s.push_str("\\backslash "),
        Some(c @ ('{' | '}' | '%' | '$' | '#' | '&' | '_')) => {
            s.push('\\');
            s.push(c);
        }
        Some(c) => command_or(sign_name(c).filter(|_| !c.is_ascii()), c, s),
    }
}

/// Whether the run is an upright name, as functions have.
fn is_name(r: &MRun) -> bool {
    r.sty == Some(MSty::Plain) && !r.nor && r.scr == MScr::Roman && !r.text.is_empty() && !r.text.contains('&')
}

fn is_function(r: &MRun) -> bool {
    is_name(r) && FUNCTION_NAMES.contains(&r.text.as_str())
}

/// The name of a function, before its operand.
fn function_name(name: &[MNode], s: &mut String, depth: usize) {
    if !upright_name(name, s, depth) {
        s.push_str("\\operatorname");
        braced(&italic(name.to_vec()), s, depth);
    }
    s.push(' ');
}

/// An upright name with its scripts, as a function has it; otherwise nothing is written.
fn upright_name(name: &[MNode], s: &mut String, depth: usize) -> bool {
    let (word, limit, sub, sup) = match name {
        [MNode::Lim { upper: false, e, lim }] => (e.as_slice(), Some(lim), None, None),
        [MNode::Script { kind: ScriptKind::Sup, base, sup, .. }] => match base.as_slice() {
            [MNode::Lim { upper: false, e, lim }] => (e.as_slice(), Some(lim), None, Some(sup)),
            base => (base, None, None, Some(sup)),
        },
        [MNode::Script { kind: ScriptKind::Sub, base, sub, .. }] => (base.as_slice(), None, Some(sub), None),
        [MNode::Script { kind: ScriptKind::SubSup, base, sub, sup }] => (base.as_slice(), None, Some(sub), Some(sup)),
        name => (name, None, None, None),
    };
    let [MNode::Run(r)] = word else { return false };
    if !is_name(r) {
        return false;
    }
    // Whether a subscript goes underneath, which means nothing without one.
    let limits = limit.is_some() || (sub.is_none() && takes_limits(&r.text));
    if is_function(r) && takes_limits(&r.text) == limits {
        s.push('\\');
        s.push_str(&r.text);
    } else {
        s.push_str(if limits { "\\operatorname*{" } else { "\\operatorname{" });
        chars(&r.text, s);
        s.push('}');
    }
    scripts(limit.or(sub), sup, s, depth);
    true
}

/// The letters that have the style of mathematics, which are italic, said to be.
fn italic(a: Arg) -> Arg {
    a.into_iter()
        .map(|n| match n {
            MNode::Run(mut r) if !r.nor && r.scr == MScr::Roman && r.text.contains(char::is_alphabetic) => {
                r.sty = r.sty.or(Some(MSty::Italic));
                MNode::Run(r)
            }
            other => map_args(other, &italic),
        })
        .collect()
}

fn scripts(sub: Option<&Arg>, sup: Option<&Arg>, s: &mut String, depth: usize) {
    if let Some(sub) = sub {
        s.push('_');
        operand(sub, s, depth);
    }
    if let Some(sup) = sup {
        s.push('^');
        operand(sup, s, depth);
    }
}

fn run_tex(r: &MRun, last: bool, s: &mut String) {
    if r.text.is_empty() {
        return;
    }
    if r.nor {
        s.push_str(match r.sty {
            Some(MSty::Bold | MSty::BoldItalic) => "\\textbf{",
            Some(MSty::Italic) => "\\textit{",
            _ => "\\text{",
        });
        words_tex(&r.text, s);
        s.push('}');
        return;
    }
    if last && is_function(r) {
        // With nothing after it the name stays one; else it would take that as its operand.
        s.push('\\');
        s.push_str(&r.text);
        s.push(' ');
        return;
    }
    let style = match r.sty {
        Some(MSty::Bold) => "\\mathbf{",
        Some(MSty::BoldItalic) => "\\boldsymbol{",
        Some(MSty::Italic) if r.scr == MScr::Roman => "\\mathit{",
        Some(MSty::Plain) if r.scr == MScr::Roman && r.text.chars().any(|c| c.is_alphabetic()) => "\\mathrm{",
        _ => "",
    };
    let alphabet = match r.scr {
        MScr::Roman => "",
        MScr::DoubleStruck => "\\mathbb{",
        MScr::Script => "\\mathcal{",
        MScr::Fraktur => "\\mathfrak{",
        MScr::SansSerif => "\\mathsf{",
        MScr::Monospace => "\\mathtt{",
    };
    s.push_str(style);
    s.push_str(alphabet);
    chars(&r.text, s);
    for open in [style, alphabet] {
        if !open.is_empty() {
            s.push('}');
        }
    }
}

fn node(n: &MNode, next: Option<&MNode>, s: &mut String, depth: usize) {
    match n {
        MNode::Run(r) => run_tex(r, next.is_none(), s),
        MNode::Frac { kind, num, den } => match kind {
            FracKind::NoBar => {
                s.push_str("\\genfrac{}{}{0pt}{}");
                braced(num, s, depth);
                braced(den, s, depth);
            }
            FracKind::Linear | FracKind::Skewed => {
                braced(num, s, depth);
                s.push('/');
                braced(den, s, depth);
            }
            FracKind::Bar => {
                s.push_str("\\frac");
                braced(num, s, depth);
                braced(den, s, depth);
            }
        },
        MNode::Script { kind: ScriptKind::Pre, base, sub, sup } => {
            s.push_str("{}");
            scripts(Some(sub), Some(sup), s, depth);
            braced(base, s, depth);
        }
        MNode::Script { kind, base, sub, sup } => {
            operand(base, s, depth);
            scripts((*kind != ScriptKind::Sup).then_some(sub), (*kind != ScriptKind::Sub).then_some(sup), s, depth);
        }
        MNode::Rad { deg, deg_hide, e } => {
            s.push_str("\\sqrt");
            if !deg_hide && !deg.is_empty() {
                let mut inner = String::new();
                arg(deg, None, &mut inner, depth);
                // A bracket in it would end it.
                let (open, close) = if inner.contains(']') { ("[{", "}]") } else { ("[", "]") };
                s.push_str(open);
                s.push_str(&inner);
                s.push_str(close);
            }
            braced(e, s, depth);
        }
        MNode::Nary { chr, lim_loc, sub_hide, sup_hide, sub, sup, e, .. } => {
            match name_of(*chr) {
                Some(n) => {
                    s.push('\\');
                    s.push_str(n);
                }
                None => s.push(*chr),
            }
            match lim_loc {
                Some(crate::math::LimLoc::UndOvr) => s.push_str("\\limits"),
                Some(crate::math::LimLoc::SubSup) if !crate::math::is_integral(*chr) => s.push_str("\\nolimits"),
                _ => {}
            }
            scripts(Some(sub).filter(|sub| !sub_hide && !sub.is_empty()), Some(sup).filter(|sup| !sup_hide && !sup.is_empty()), s, depth);
            s.push(' ');
            // Without braces the operand is all up to a sign that ends one (`stops`).
            let ended = next.is_none_or(stops);
            let whole = e.iter().all(|n| match n {
                MNode::Run(r) => !r.text.contains(is_stop),
                MNode::Frac { kind, .. } => !matches!(kind, FracKind::Linear | FracKind::Skewed),
                MNode::Boxed { .. } | MNode::Phant { show: true, .. } => false,
                n => !is_script_of_nothing(n),
            });
            if ended && whole { arg(e, next, s, depth) } else { braced(e, s, depth) }
        }
        MNode::Delim { beg, end, sep, elems, .. } => {
            if (*beg, *end) == (Some('('), Some(')'))
                && let Some((num, den)) = binom(elems)
            {
                s.push_str("\\binom");
                braced(num, s, depth);
                braced(den, s, depth);
                return;
            }
            s.push_str("\\left");
            delim_tex(*beg, s);
            for (i, e) in elems.iter().enumerate() {
                if i > 0 {
                    s.push_str("\\middle");
                    delim_tex(sep.or(Some('|')), s);
                }
                arg(e, None, s, depth);
            }
            s.push_str("\\right");
            delim_tex(*end, s);
        }
        MNode::Func { name, e } => {
            function_name(name, s, depth);
            operand(e, s, depth);
        }
        MNode::Lim { upper, e, lim } => match e.as_slice() {
            // `\lim_{…}` keeps its name; other bases stack.
            [MNode::Run(r)] if !upper && next.is_none() && is_function(r) && takes_limits(&r.text) => {
                function_name(std::slice::from_ref(n), s, depth);
            }
            [MNode::GroupChr { chr, top, e: inner }] if top == upper && group_command(*chr, *top).is_some() => {
                s.push_str(group_command(*chr, *top).unwrap_or_default());
                braced(inner, s, depth);
                s.push(if *upper { '^' } else { '_' });
                operand(lim, s, depth);
            }
            _ => {
                s.push_str(if *upper { "\\overset" } else { "\\underset" });
                braced(lim, s, depth);
                braced(e, s, depth);
            }
        },
        MNode::Acc { chr, e } => {
            let cmd = match chr {
                '\u{302}' => Some("hat"),
                '\u{303}' => Some("tilde"),
                '\u{307}' => Some("dot"),
                '\u{308}' => Some("ddot"),
                '\u{20DB}' => Some("dddot"),
                '\u{30C}' => Some("check"),
                '\u{306}' => Some("breve"),
                '\u{301}' => Some("acute"),
                '\u{300}' => Some("grave"),
                '\u{305}' | '\u{AF}' => Some("bar"),
                '\u{20D6}' => Some("overleftarrow"),
                '\u{20E1}' => Some("overleftrightarrow"),
                '\u{20D7}' => Some("vec"),
                '\u{30A}' => Some("mathring"),
                other => name_of(*other).filter(|_| is_combining(*other)),
            };
            match cmd {
                Some(cmd) => {
                    s.push('\\');
                    s.push_str(cmd);
                    braced(e, s, depth);
                }
                // One without a name is its own sign, over what it stands on.
                None => over(*chr, true, e, s, depth),
            }
        }
        MNode::Bar { top, e } => {
            s.push_str(if *top { "\\overline" } else { "\\underline" });
            braced(e, s, depth);
        }
        MNode::BorderBox { e, .. } => {
            s.push_str("\\boxed");
            braced(e, s, depth);
        }
        MNode::Boxed { e } | MNode::Phant { show: true, e, .. } => braced(e, s, depth),
        MNode::GroupChr { chr, top, e } => match group_command(*chr, *top) {
            Some(cmd) => {
                s.push_str(cmd);
                braced(e, s, depth);
            }
            None => over(*chr, *top, e, s, depth),
        },
        MNode::EqArr { rows } => {
            if rows.len() == 1
                && let Some(row) = rows.first()
                && crate::math::has_number_mark(row)
            {
                numbered_tex(row, next, s, depth);
                return;
            }
            s.push_str("\\begin{aligned}");
            for (i, r) in rows.iter().enumerate() {
                if i > 0 {
                    s.push_str("\\\\");
                }
                let at = s.len();
                row_tex(r, s, depth);
                no_option(s, at);
            }
            if rows.len() > 1 && rows.last().is_some_and(Vec::is_empty) {
                s.push_str("\\\\");
            }
            s.push_str("\\end{aligned}");
        }
        MNode::Matrix { rows, col_jc } => {
            let env = if col_jc.iter().all(|jc| *jc == ColJc::Center) { "matrix" } else { "array" };
            s.push_str(&format!("\\begin{{{env}}}"));
            if env == "array" {
                s.push('{');
                for i in 0..rows.iter().map(Vec::len).max().unwrap_or(0).max(col_jc.len()) {
                    s.push(match col_jc.get(i).copied().unwrap_or_default() {
                        ColJc::Left => 'l',
                        ColJc::Center => 'c',
                        ColJc::Right => 'r',
                    });
                }
                s.push('}');
            }
            for (i, r) in rows.iter().enumerate() {
                if i > 0 {
                    s.push_str("\\\\");
                }
                let at = s.len();
                for (j, c) in r.iter().enumerate() {
                    if j > 0 {
                        s.push('&');
                    }
                    arg(c, None, s, depth);
                }
                no_option(s, at);
            }
            if rows.len() > 1 && rows.last().is_some_and(|r| matches!(r.as_slice(), [cell] if cell.is_empty())) {
                s.push_str("\\\\");
            }
            s.push_str(&format!("\\end{{{env}}}"));
        }
        MNode::Phant { e, .. } => {
            s.push_str("\\phantom");
            braced(e, s, depth);
        }
    }
}

/// A row that begins at `at` with a bracket or a star: an empty group keeps them from being read as what the
/// command before it takes (`\\[2pt]`, `\\*`).
fn no_option(s: &mut String, at: usize) {
    if s.get(at..).is_some_and(|row| row.starts_with(['[', '*'])) {
        s.insert_str(at, "{}");
    }
}

/// The parts of the fraction without a rule that is all there is in the brackets.
fn binom(elems: &[Arg]) -> Option<(&Arg, &Arg)> {
    let [only] = elems else { return None };
    match only.as_slice() {
        [MNode::Frac { kind: FracKind::NoBar, num, den }] => Some((num, den)),
        _ => None,
    }
}

/// The command that draws the stretched sign `chr` over or under something.
fn group_command(chr: char, top: bool) -> Option<&'static str> {
    Some(match (chr, top) {
        ('⏞', true) => "\\overbrace",
        ('⏟', false) => "\\underbrace",
        ('⏜', true) => "\\overparen",
        ('⏝', false) => "\\underparen",
        ('⎴', true) => "\\overbracket",
        ('⎵', false) => "\\underbracket",
        _ => return None,
    })
}

/// A sign over or under something.
fn over(chr: char, top: bool, e: &[MNode], s: &mut String, depth: usize) {
    s.push_str(if top { "\\overset{" } else { "\\underset{" });
    chars(&chr.to_string(), s);
    s.push('}');
    braced(e, s, depth);
}

/// An equation with its number, which stands behind the mark (`#`) and may be in any run of the row.
fn numbered_tex(row: &[MNode], next: Option<&MNode>, s: &mut String, depth: usize) {
    for (i, n) in row.iter().enumerate() {
        if let MNode::Run(r) = n
            && !r.lit
            && let Some((before, number)) = r.text.split_once('#')
        {
            let part = |text: &str| MNode::Run(MRun { text: text.to_string(), ..r.clone() });
            let equation: Arg = row.iter().take(i).cloned().chain([part(before)]).collect();
            arg(&equation, None, s, depth);
            s.push_str("\\eqno ");
            let number: Arg = std::iter::once(part(number)).chain(row.iter().skip(i + 1).cloned()).collect();
            arg(&number, next, s, depth);
            return;
        }
    }
}

/// A row of an aligned equation, whose marks (`&`) stand in its runs.
fn row_tex(r: &[MNode], s: &mut String, depth: usize) {
    let mut cells: Vec<Arg> = vec![Vec::new()];
    for n in r {
        match n {
            MNode::Run(run) if !run.lit && run.text.contains('&') => {
                for (k, part) in run.text.split('&').enumerate() {
                    if k > 0 {
                        cells.push(Vec::new());
                    }
                    if let Some(cell) = cells.last_mut() {
                        cell.push(MNode::Run(MRun { text: part.to_string(), ..run.clone() }));
                    }
                }
            }
            other => {
                if let Some(cell) = cells.last_mut() {
                    cell.push(other.clone());
                }
            }
        }
    }
    for (i, cell) in cells.iter_mut().enumerate() {
        if i > 0 {
            s.push('&');
        }
        cell.retain(|n| !matches!(n, MNode::Run(r) if r.text.is_empty()));
        arg(cell, None, s, depth);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{LimLoc, MathJc};

    #[test]
    fn latex_structures() {
        let n = parse_latex(r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}");
        assert_eq!(crate::math::to_linear(&n), "x=(-b±√(b^2-4ac))/2a");
        let n = parse_latex(r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}");
        let MNode::Nary { chr, sub, sup, e, .. } = &n[0] else { panic!("{n:#?}") };
        assert_eq!((*chr, sub.len(), sup.len()), ('∑', 1, 1));
        assert!(matches!(e.first(), Some(MNode::Script { .. })), "{e:#?}");
        let n = parse_latex(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
        assert!(
            matches!(&n[0], MNode::Delim { beg: Some('('), elems, .. } if matches!(elems[0][0], MNode::Matrix { ref rows, .. } if rows.len() == 2))
        );
        let n = parse_latex(r"f(x)=\begin{cases} x & x\ge 0\\ -x & x<0\end{cases}");
        assert!(n.iter().any(|m| matches!(m, MNode::Delim { beg: Some('{'), end: None, .. })), "{n:#?}");
        let n = parse_latex(r"\lim_{n\to\infty}\left(1+\frac{1}{n}\right)^n");
        assert!(matches!(&n[0], MNode::Func { .. }), "{n:#?}");
        let n = parse_latex(r"\mathbb{R}\hat{x}\text{ if }\overbrace{a+b}^{k}");
        assert!(matches!(&n[0], MNode::Run(r) if r.scr == MScr::DoubleStruck));
        let _ = (LimLoc::UndOvr, MathJc::Center);
    }

    #[test]
    fn latex_round_trip() {
        for lin in ["x=(-b±√(b^2-4ac))/2a", "∑_(i=1)^n▒i^2", "√(3&x)", "a⃗+x̂", "■(a&b@c&d)", "sin⁡x+cos⁡y", "e^(-x^2)"] {
            let n = crate::math::parse_linear(lin);
            let tex = to_latex(&n);
            let back = parse_latex(&tex);
            assert_eq!(crate::math::to_linear(&back), crate::math::to_linear(&n), "{lin} → {tex}");
        }
    }

    #[test]
    fn hostile_latex_never_panics() {
        for s in ["", "\\", "{", "}", "^", "_", "\\frac", "\\sqrt[", "\\left(", "\\right)", "\\begin{matrix", "&&\\\\", "{{{{", "\\end{x}", "a^^b__c"]
        {
            let _ = to_latex(&parse_latex(s));
        }
        let deep = "{".repeat(5000);
        let _ = parse_latex(&deep);
        let deep = "\\frac{".repeat(3000);
        let _ = parse_latex(&deep);
        let deep = "\\sqrt".repeat(5000);
        let _ = parse_latex(&deep);
        let deep = "\\hat".repeat(5000) + "x";
        let _ = parse_latex(&deep);
    }

    fn linear(tex: &str) -> String {
        crate::math::to_linear(&parse_latex(tex))
    }

    /// The formula as its LaTeX says it, whatever it was made from: a letter's look is its style, other signs
    /// have none; what is the default is not said.
    fn said(a: Arg) -> Arg {
        let node = |n: MNode| match map_args(n, &said) {
            MNode::Run(mut r) => {
                r.text = r.text.replace('−', "-");
                r.lit = false;
                if r.nor {
                    r.sty = r.sty.or(Some(MSty::Plain));
                } else if r.sty == Some(MSty::Plain) && !r.text.contains(char::is_alphabetic)
                    || r.sty == Some(MSty::Italic) && r.text.chars().all(char::is_alphabetic)
                {
                    r.sty = None;
                }
                MNode::Run(r)
            }
            MNode::Rad { deg, e, .. } => MNode::Rad { deg_hide: deg.is_empty(), deg, e },
            MNode::Nary { chr, lim_loc, sub, sup, e, .. } => {
                let lim_loc = lim_loc.filter(|l| *l != LimLoc::SubSup || !crate::math::is_integral(chr));
                MNode::Nary { chr, lim_loc, grow: false, sub_hide: sub.is_empty(), sup_hide: sup.is_empty(), sub, sup, e }
            }
            MNode::Delim { beg, end, sep, elems, .. } => {
                let sep = (elems.len() > 1).then(|| sep.unwrap_or('|'));
                MNode::Delim { beg, end, sep, grow: true, shp_match: false, elems }
            }
            MNode::Matrix { rows, mut col_jc } => {
                if col_jc.iter().all(|jc| *jc == ColJc::Center) {
                    col_jc.clear();
                }
                MNode::Matrix { rows, col_jc }
            }
            n => n,
        };
        merge_runs(a.into_iter().filter(|n| !matches!(n, MNode::Run(r) if r.text.is_empty())).map(node).collect())
    }

    fn reads_back(nodes: &Arg) {
        let tex = to_latex(nodes);
        assert_eq!(said(parse_latex(&tex)), said(nodes.clone()), "{} → {tex}", crate::math::to_linear(nodes));
        assert_eq!(read_latex(&tex).unread, Vec::<String>::new(), "{tex}");
    }

    #[test]
    fn words_keep_their_blanks_and_signs() {
        for (tex, words) in [
            (r"\text{true positive}", "true positive"),
            (r"\text{ if }", " if "),
            (r"\text {a b}", "a b"),
            (r"\textrm{a  b}", "a  b"),
            (r"\textbf{a b}", "a b"),
            (r"\textit{a b}", "a b"),
            (r"\mbox{a b}", "a b"),
            ("\\text{a b\n  c}", "a b c"),
            (r"\text{a~b}", "a\u{A0}b"),
            ("\\text{a\u{A0}b}", "a\u{A0}b"),
            (r"\text{50\% of \$5 \& a\_b \#1 \{c\}}", "50% of $5 & a_b #1 {c}"),
            (r"\text{a^b_c}", "a^b_c"),
            (r"\text{a {b c} d}", "a b c d"),
            (r"\text{a\ b\,c\quad d}", "a b\u{2009}c\u{2003}d"),
            (r"\text{a\textbackslash{}b\textasciitilde{}c\textasciicircum{}d}", "a\\b~c^d"),
        ] {
            let n = parse_latex(tex);
            assert!(matches!(n.as_slice(), [MNode::Run(r)] if r.nor && r.text == words), "{tex}: {n:?}");
            reads_back(&n);
        }
        // Outside of words blanks mean nothing, and a number sign of the words numbers nothing.
        assert_eq!(linear(r"a b\text{ and }c d"), "ab and cd");
        assert_eq!(linear(r"x_{\text{true positive}}+1"), "x_(true positive)+1");
        assert!(!matches!(parse_latex(r"\text{no. #1}").as_slice(), [MNode::EqArr { .. }]));
    }

    #[test]
    fn lines_outside_an_environment_stay_lines() {
        for (tex, lin) in [
            (r"a=b \\ c=d", "█(a=b@c=d)"),
            (r"a&=b \\ c&=d", "█(a&=b@c&=d)"),
            (r"a \\ b \\ c", "█(a@b@c)"),
            (r"a \\ \\ c", "█(a@@c)"),
            (r"\frac{a \\ b}{c}", "(█(a@b))/c"),
            (r"\left\{a \\ b\right.", "├{█(a@b)┤"),
            (r"\sum_{i<n \\ j<m} x", "∑_(█(i<n@j<m))▒x"),
            // At the end it starts no line.
            (r"a=b \\", "a=b"),
            (r"\begin{matrix}a & b \\ c & d \\ \end{matrix}", "■(a&b@c&d)"),
        ] {
            assert_eq!(linear(tex), lin, "{tex}");
            reads_back(&parse_latex(tex));
        }
    }

    #[test]
    fn the_columns_of_an_array_are_its_alignment() {
        let columns = |tex: &str| match parse_latex(tex).as_slice() {
            [MNode::Matrix { rows, col_jc }] => (crate::math::to_linear(&[MNode::Matrix { rows: rows.clone(), col_jc: Vec::new() }]), col_jc.clone()),
            other => panic!("{tex}: {other:?}"),
        };
        let (l, c, r) = (ColJc::Left, ColJc::Center, ColJc::Right);
        for (tex, jc) in [
            (r"\begin{array}{cc}a&b\\c&d\end{array}", vec![]),
            (r"\begin{array}{lr}a&b\\c&d\end{array}", vec![l, r]),
            (r"\begin{array}[t]{l c}a&b\\c&d\end{array}", vec![l, c]),
            (r"\begin{array}{*{2}{r}}a&b\\c&d\end{array}", vec![r, r]),
            (r"\begin{array}{l@{}p{2cm}}a&b\\c&d\end{array}", vec![l, l]),
            (r"\begin{array}{|l|r|}a&b\\c&d\end{array}", vec![l, r]),
            (r"\begin{matrix}a&b\\c&d\end{matrix}", vec![]),
        ] {
            assert_eq!(columns(tex), ("■(a&b@c&d)".to_string(), jc), "{tex}");
            reads_back(&parse_latex(tex));
        }
        assert_eq!(to_latex(&parse_latex(r"\begin{array}{lr}a&b\\c&d\end{array}")), r"\begin{array}{lr}a&b\\c&d\end{array}");
        // How many columns of pairs there are is no part of the formula.
        assert_eq!(linear(r"\begin{alignedat}{2}a&=b\\c&=d\end{alignedat}"), "█(a&=b@c&=d)");
    }

    #[test]
    fn the_name_of_an_operator_is_mathematics() {
        assert_eq!(linear(r"\operatorname{arg\,max}f"), "arg\u{2009}max\u{2061}f");
        assert_eq!(linear(r"\operatorname{arg\,max}_{x}f(x)"), "(arg\u{2009}max)_x\u{2061}f(x)");
        // With `*` the subscript goes underneath.
        assert_eq!(linear(r"\operatorname*{arg\,max}_x f"), "(arg\u{2009}max)┬x\u{2061}f");
        for tex in [r"\operatorname{arg\,max}f", r"\operatorname*{arg\,max}_x f", r"\operatorname{rank}A", r"\operatorname{tr}_n^2A"] {
            reads_back(&parse_latex(tex));
        }
    }

    #[test]
    fn braces_are_written_where_they_say_something() {
        for tex in [
            "E=mc^2",
            "a_{ij}",
            "a_i^2",
            "x^{-1}",
            "x^{n+1}",
            "{ab}^2",
            r"\alpha ^\beta ",
            r"x=\frac{-b\pm \sqrt{b^2-4ac}}{2a}",
            r"\int_0^1 x^2dx",
            r"\sum_{i=1}^n i^2=1",
            r"\sqrt[3]{x}",
            r"\sin x+\cos 2x",
            r"\lim_{n\to \infty } x",
            r"\begin{matrix}a&b\\c&d\end{matrix}",
            r"\mathbb{R}",
            r"\text{50\% of \$5 \& a\_b}",
        ] {
            assert_eq!(to_latex(&parse_latex(tex)), tex.replace(r"\to ", r"\rightarrow ").trim());
        }
    }

    /// Every construct of the format, as it is written and read and written.
    #[test]
    fn what_is_written_reads_back_as_the_same_formula() {
        for tex in [
            // Scripts.
            r"x^2",
            r"x_1^2",
            r"x^2_1",
            r"{x_1}^2",
            r"{x^2}^3",
            r"{ab}_c",
            r"x^{y^{z}}",
            r"x'",
            r"{}^2",
            r"{}_a^bX",
            r"{}_a^b{XY}",
            r"{}_a^b+X",
            r"(a+b)^2",
            r"x^\frac{1}{2}",
            r"\frac{a}{b}^2",
            r"\mathbf{v}^2",
            // Fractions and roots.
            r"\frac12",
            r"\frac{\frac{a}{b}}{c}",
            r"\binom{n}{k}",
            r"\genfrac{}{}{0pt}{}{a}{b}",
            r"\genfrac{[}{]}{0pt}{}{a}{b}",
            r"\genfrac{(}{)}{}{}{a}{b}",
            r"\sqrt{x}",
            r"\sqrt[3]{x}",
            r"\sqrt[{[a]}]{x}",
            // Big operators.
            r"\sum_{i=1}^n i^2=1",
            r"\sum_{i=1}^{n}{(a+b)}c",
            r"\sum{}x",
            r"\sum x\,y+\int y",
            r"\sum\nolimits_a^b x",
            r"\int\limits_a^b x",
            r"\int_0^1\int_0^1xy",
            r"\prod_{i}{a=b}",
            r"{\sum_a b}^2",
            r"\bigcup_{i\in I}A_i\cap B",
            r"\oint ",
            // Brackets.
            r"\left(\frac{a}{b}\right)",
            r"\left[a\middle|b\middle|c\right]",
            r"\left\langle a\middle\|b\right\rangle",
            r"\left\{a\right.",
            r"\left.a\right|",
            r"\left\backslash a\right/",
            r"\bigl(a\bigr)",
            r"(a,b]",
            r"|x|",
            // Functions and limits.
            r"\sin x",
            r"\sin{2x}+1",
            r"\sin^2x",
            r"\sin x^2",
            r"\sin",
            r"\log_2x",
            r"\log_2",
            r"\lim_{n\to\infty}a_n",
            r"\lim_{n\to\infty}",
            r"\lim\nolimits_{n}a",
            r"\max_x^2y",
            r"\max^2y",
            r"\sin\cos x",
            r"\operatorname{sin}x",
            r"\operatorname{foo}",
            r"\mathrm{sin}x",
            r"\operatorname{a-b}x",
            // Things over and under others.
            r"\overset{a}{b}",
            r"\underset{a}{b}",
            r"\stackrel{a}{=}",
            r"\overbrace{a+b}^{k}",
            r"\underbrace{a+b}_{k}",
            r"\overbrace{a}^k+1",
            r"\overbrace{a}",
            r"\underbrace{a}^2",
            r"\overparen{a}",
            r"\underparen{a}",
            r"\overbracket{a}^b\underbracket{a}_b",
            r"\overline{a}",
            r"\underline{a}",
            r"\boxed{a+b}",
            r"\phantom{a}",
            r"\hat{a}\tilde{a}\dot{a}\ddot{a}\dddot{a}\check{a}\breve{a}\acute{a}\grave{a}\bar{a}\vec{a}\mathring{a}",
            r"\widehat{abc}\overleftarrow{a}\overleftrightarrow{a}",
            r"\hat x^2",
            r"\Bar{a}\lhvec{a}",
            // Rows.
            r"\begin{matrix}a\end{matrix}",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\begin{bmatrix}a&\\&d\end{bmatrix}",
            r"\begin{Bmatrix}a\\b\end{Bmatrix}",
            r"\begin{vmatrix}a\\b\end{vmatrix}",
            r"\begin{Vmatrix}a\\b\end{Vmatrix}",
            r"\begin{matrix}a\\\\\end{matrix}",
            r"\begin{array}{lcr}a&b&c\\d&e&f\end{array}",
            r"\begin{cases}x&x\ge0\\-x&x<0\end{cases}",
            r"\begin{rcases}x\\y\end{rcases}",
            r"\begin{aligned}a&=b\\&=\frac{c}{d}\end{aligned}",
            r"\begin{aligned}a\\\\\end{aligned}",
            r"\begin{matrix}\begin{aligned}a&b\\c&d\end{aligned}&e\end{matrix}",
            r"a\\b",
            r"E=mc^2\eqno(1)",
            r"\#1\&2\&\text{\#3}",
            // Looks.
            r"\mathrm{abc}\mathbf{abc}\mathit{abc}\boldsymbol{abc}",
            r"\mathbb{R}\mathcal{L}\mathfrak{g}\mathsf{a}\mathtt{b}",
            r"\mathbf{\mathcal{L}}",
            r"\boldsymbol{\alpha+1}",
            r"\mathrm{d}x",
            r"\mathrm{x_1}",
            r"\text{a b}\textbf{c d}\textit{e f}",
            r"\text{ a }x\text{}",
            // Signs.
            r"\{a\}\%\$\_\backslash\sim\|",
            r"a\ b~c\,d\:e\;f\!g\quad h\qquad i",
            r"a\ne b\pm c\cdot d\to\infty",
            r"\doubleR\scriptL",
        ] {
            reads_back(&parse_latex(tex));
        }
        for lin in [
            "x=(-b±√(b^2-4ac))/2a",
            "(a+b)^n=∑_(k=0)^n▒(n¦k)a^k b^(n-k)",
            "e^x=1+x/1!+x^2/2!+x^3/3!+⋯",
            "f(x)=a_0+∑_(n=1)^∞▒(a_n cos⁡((nπx)/L)+b_n sin⁡((nπx)/L))",
            "lim┬(n→∞)⁡(1+1/n)^n",
            "∬▒f(x,y)dxdy",
            "├{█(x&x≥0@-x&x<0)┤",
            "(■(a&b@c&d))",
            "⟨a│b│c⟩",
            "⌈x⌉+⌊y⌋+‖z‖",
            "_a^b▒X",
            "√(3&x)+√x",
            "⏞(a+b)┴k",
            "⏟(a+b)┬k",
            "¯a+▁b+▭c+⟡d",
            "a⃗+x̂+ẏ",
            "max┬x⁡f",
            "E=mc^2#(1)",
            "a^(-1)+a^′",
            "█(a&=b@&=c)",
        ] {
            reads_back(&crate::math::parse_linear(lin));
        }
    }

    #[test]
    fn chains_without_end_are_read_and_written() {
        for part in [
            "^a",
            "_a",
            "'",
            r"\\",
            "&",
            r"\sum",
            r"\sum x",
            r"\sin",
            r"\sin^a",
            r"\lim_",
            r"{}_a^b",
            "{x^a",
            r"\sum{",
            r"\text{",
            r"\text a",
            r"\operatorname",
            r"\begin{array}",
            r"\begin{array}{*{9}{*{9}{l}}}",
            r"\left(",
            r"\middle|",
            r"\sqrt[",
            r"\genfrac",
            r"\overset",
        ] {
            let nodes = parse_latex(&format!("x{}", part.repeat(MAX_CHARS / part.len())));
            let _ = (to_latex(&nodes), crate::math::to_linear(&nodes));
        }
        // What nests too often stands beside instead.
        let many = MAX_CHAINED + 10;
        for (tex, sign) in [(format!("x{}", "^@".repeat(many)), '@'), (format!("{} x", r"\sum".repeat(many)), '∑')] {
            let read = read_latex(&tex);
            assert_eq!(format!("{:?}", read.nodes).matches(sign).count(), many);
            assert!(!read.unread.is_empty());
        }
    }

    /// A node of every kind and form alone, with the other things around it, and in it.
    #[test]
    fn every_kind_of_node_reads_back() {
        let t = |s: &str| vec![run(s)];
        let mut nodes = vec![
            MNode::Frac { kind: FracKind::Bar, num: t("a+b"), den: t("2") },
            MNode::Frac { kind: FracKind::NoBar, num: t("a"), den: t("b") },
            MNode::Func { name: vec![MNode::Run(MRun::plain("sin"))], e: t("x") },
            MNode::Func { name: vec![MNode::Run(MRun::plain("tr"))], e: t("2x") },
            MNode::Func { name: t("f"), e: t("x") },
            MNode::Bar { top: true, e: t("ab") },
            MNode::Bar { top: false, e: t("ab") },
            MNode::BorderBox { hide: [false; 4], strike: [false; 4], e: t("ab") },
            MNode::Phant { show: false, zero_wid: false, zero_asc: false, zero_desc: false, e: t("ab") },
            MNode::EqArr { rows: vec![t("a&=b"), t("&=c")] },
            MNode::EqArr { rows: vec![t("a"), Vec::new()] },
            MNode::EqArr { rows: vec![t("a=b#(1)")] },
            MNode::Matrix { rows: vec![vec![t("a"), Vec::new()], vec![Vec::new(), t("d")]], col_jc: vec![ColJc::Center; 2] },
            MNode::Matrix { rows: vec![vec![t("a"), t("b")]], col_jc: vec![ColJc::Left, ColJc::Right] },
            MNode::Run(MRun { text: "a b".into(), nor: true, ..Default::default() }),
            MNode::Run(MRun { text: " 5% {x}\\y~z^w ".into(), nor: true, ..Default::default() }),
            MNode::Run(MRun::new("a b\u{A0}c\u{2009}d\u{205F}e\u{2005}f\u{2003}g")),
            MNode::Run(MRun::new("a_d{e}f\\g%h$i")),
            MNode::Run(MRun { text: "a&b#c".into(), lit: true, ..Default::default() }),
        ];
        for upper in [true, false] {
            nodes.push(MNode::Lim { upper, e: t("ab"), lim: t("n→∞") });
            nodes.push(MNode::Lim { upper, e: vec![MNode::Run(MRun::plain("lim"))], lim: t("n") });
            for chr in if upper { ['⏞', '⏜', '⎴'] } else { ['⏟', '⏝', '⎵'] } {
                nodes.push(MNode::GroupChr { chr, top: upper, e: t("ab") });
                nodes.push(MNode::Lim { upper, e: vec![MNode::GroupChr { chr, top: upper, e: t("ab") }], lim: t("k") });
            }
        }
        for kind in [ScriptKind::Sup, ScriptKind::Sub, ScriptKind::SubSup, ScriptKind::Pre] {
            for base in [t("x"), t("ab"), t("−1"), Vec::new(), vec![MNode::Bar { top: true, e: t("a") }], vec![MNode::Run(MRun::plain("sin"))]] {
                let sub = if matches!(kind, ScriptKind::Sup) { Vec::new() } else { t("i+1") };
                let sup = if matches!(kind, ScriptKind::Sub) { Vec::new() } else { t("2") };
                if !(base.is_empty() && matches!(kind, ScriptKind::SubSup | ScriptKind::Pre)) {
                    nodes.push(MNode::Script { kind, base, sub, sup });
                }
            }
        }
        for deg in [Vec::new(), t("3"), t("[n]")] {
            nodes.push(MNode::Rad { deg_hide: deg.is_empty(), deg, e: t("x+1") });
        }
        for chr in ['∑', '∫', '⋃', '⨌', '∱'] {
            for lim_loc in [None, Some(LimLoc::UndOvr), Some(LimLoc::SubSup)] {
                for (sub, sup) in [(t("a"), t("b+1")), (t("a=1"), Vec::new()), (Vec::new(), t("b")), (Vec::new(), Vec::new())] {
                    for e in [t("x"), t("a+b"), Vec::new()] {
                        let (sub_hide, sup_hide) = (sub.is_empty(), sup.is_empty());
                        nodes.push(MNode::Nary { chr, lim_loc, grow: false, sub_hide, sup_hide, sub: sub.clone(), sup: sup.clone(), e });
                    }
                }
            }
        }
        for (beg, end) in [('(', ')'), ('[', ']'), ('{', '}'), ('|', '|'), ('‖', '‖'), ('⟨', '⟩'), ('⌈', '⌉'), ('⟦', '⟧'), ('/', '\\'), ('↑', '↓')]
        {
            for (beg, end) in [(Some(beg), Some(end)), (Some(beg), None), (None, Some(end))] {
                nodes.push(MNode::Delim { beg, end, sep: None, grow: true, shp_match: false, elems: vec![t("a")] });
                nodes.push(MNode::Delim { beg, end, sep: beg, grow: true, shp_match: false, elems: vec![t("a"), t("b")] });
            }
        }
        for chr in ['\u{302}', '\u{303}', '\u{305}', '\u{30A}', '\u{20D0}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20E1}', '\u{33F}'] {
            nodes.push(MNode::Acc { chr, e: t("ab") });
        }
        for scr in [MScr::Roman, MScr::DoubleStruck, MScr::Script, MScr::Fraktur, MScr::SansSerif, MScr::Monospace] {
            for sty in [None, Some(MSty::Plain), Some(MSty::Bold), Some(MSty::BoldItalic), Some(MSty::Italic)] {
                if scr == MScr::Roman || !matches!(sty, Some(MSty::Plain | MSty::Italic)) {
                    nodes.push(MNode::Run(MRun { text: "AB".into(), sty, scr, ..Default::default() }));
                }
            }
        }
        for n in nodes {
            reads_back(&vec![n.clone()]);
            // An equation with its number stands alone.
            if matches!(&n, MNode::EqArr { rows } if rows.len() == 1) {
                continue;
            }
            for after in ["x", "+y", "2", "'"] {
                reads_back(&vec![run("z="), n.clone(), run(after)]);
            }
            reads_back(&vec![MNode::Frac { kind: FracKind::Bar, num: vec![n.clone()], den: vec![n.clone(), run("1")] }]);
            reads_back(&vec![MNode::Script { kind: ScriptKind::Sup, base: vec![n.clone()], sub: Vec::new(), sup: vec![n.clone()] }]);
            reads_back(&vec![MNode::Delim { beg: Some('('), end: Some(')'), sep: None, grow: true, shp_match: false, elems: vec![vec![n.clone()]] }]);
            reads_back(&vec![MNode::Func { name: vec![MNode::Run(MRun::plain("cos"))], e: vec![n] }, run("x")]);
        }
    }

    #[test]
    fn every_named_sign_reads_back() {
        for (name, c) in crate::math::symbols::SYMBOLS {
            if is_nary_char(*c) {
                continue;
            }
            let n = vec![run("a"), run(&c.to_string()), run("b")];
            if *c == '#' {
                continue;
            }
            let tex = to_latex(&n);
            assert_eq!(linear(&tex), format!("a{c}b"), "{name}: {tex}");
        }
    }

    #[test]
    fn what_is_not_understood_is_named() {
        for tex in [
            r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}",
            r"\text{true positive}",
            r"a \\ b",
            r"\begin{array}{lr}a&b\end{array}",
            r"\operatorname{arg\,max}f",
            "",
        ] {
            assert_eq!(read_latex(tex).unread, Vec::<String>::new(), "{tex}");
            assert_eq!(read_latex(tex).nodes, parse_latex(tex));
        }
        for (tex, unread) in [
            (r"\foo{x}+\foo+\bar x", vec![r"\foo"]),
            (r"\text{a \foo b}", vec![r"\foo"]),
            (r"\text{a $b$}", vec!["$"]),
            (r"x \tag{1}", vec![r"\tag"]),
            ("a & b", vec!["&"]),
            ("#1", vec!["#"]),
            ("$x$", vec!["$"]),
            (r"\begin{array}{l|r}a&b\end{array}", vec!["|"]),
            (r"\begin{foo}a\end{foo}", vec![r"\begin{foo}"]),
            (r"\begin{cases}a", vec![r"\begin{cases}"]),
            (r"\left(a", vec![r"\left"]),
            (r"a\right)", vec![r"\right"]),
            ("{x", vec!["{"]),
            (r"\text{x", vec!["{"]),
            ("x}", vec!["}"]),
            (r"\sqrt[3", vec!["[", "{}"]),
            (r"\frac{a}", vec!["{}"]),
            ("x^", vec!["{}"]),
            ("\\", vec!["\\"]),
        ] {
            assert_eq!(read_latex(tex).unread, unread, "{tex}");
        }
        assert!(!read_latex(&"{".repeat(5000)).unread.is_empty());
        assert!(!read_latex(&"x".repeat(MAX_CHARS + 1)).unread.is_empty());
    }

    #[test]
    fn a_script_after_nothing_is_that_of_what_stands_before() {
        for (tex, same) in [
            (r"x\!^2", r"x^2"),
            (r"x\negthinspace^2", r"x^2"),
            (r"\left(a\right)\!^2", r"\left(a\right)^2"),
            (r"\sum\!_a x", r"\sum_a x"),
            (r"\sin\!^2x", r"\sin^2x"),
            (r"\log\!\left(x\right)", r"\log\left(x\right)"),
            (r"x{}^2", r"x^2"),
            (r"R^a{}_b", r"R^a_b"),
            (r"R{}_a^b", r"R_a^b"),
            (r"R{}_a^b+c", r"R_a^b+c"),
            (r"R_a{}_b", r"{R_a}_b"),
            (r"T^a{}_b{}^c", r"{T^a_b}^c"),
        ] {
            assert_eq!(read_latex(tex), LatexRead { nodes: parse_latex(same), unread: Vec::new() }, "{tex}");
        }
        // Scripts of nothing, which are not written yet, and those before something stay apart from what is before them.
        for (sub, sup) in [(run("a"), None), (run("a"), Some(run("b")))] {
            let kind = if sup.is_some() { ScriptKind::SubSup } else { ScriptKind::Sub };
            let (sub, sup) = (vec![sub], sup.into_iter().collect());
            let nothing = MNode::Script { kind, base: Vec::new(), sub, sup };
            reads_back(&vec![nothing.clone()]);
            reads_back(&vec![nothing.clone(), run("x")]);
            reads_back(&vec![run("z"), nothing.clone(), nothing.clone(), run("x")]);
            reads_back(&vec![big_operator('∑'), nothing]);
        }
        assert_eq!(linear(r"z{}_a^bX"), "z_a^b▒X");
    }

    #[test]
    fn what_reads_as_something_else_is_named_or_read_rightly() {
        for (tex, same) in [
            (r"{a+b\over c}", r"\frac{a+b}{c}"),
            (r"x={a\over b}^2", r"x={\frac{a}{b}}^2"),
            (r"{n\atop k}", r"\genfrac{}{}{0pt}{}{n}{k}"),
            (r"{\bf x+y}z", r"\mathbf{x+y}z"),
            (r"{\rm abc}", r"\mathrm{abc}"),
            (r"x_{\rm max}", r"x_{\mathrm{max}}"),
            (r"{\bf x_i \over y}", r"\frac{\mathbf{x}_{\mathbf{i}}}{\mathbf{y}}"),
            (r"a \\* b", r"a \\ b"),
            (r"a \\[2pt] b", r"a \\ b"),
            (r"a \\*[ -.5 ex ] b", r"a \\ b"),
            (r"\begin{matrix}a\\[1em]b\end{matrix}", r"\begin{matrix}a\\b\end{matrix}"),
            (r"\begin{aligned}[t]a&=b\end{aligned}", r"\begin{aligned}a&=b\end{aligned}"),
            (r"\begin{gathered}[b]a\end{gathered}", r"\begin{gathered}a\end{gathered}"),
            (r"\begin{alignedat}[c]{1}a&=b\end{alignedat}", r"\begin{alignedat}{1}a&=b\end{alignedat}"),
            (r"\begin{pmatrix*}[r]a&b\\c\end{pmatrix*}", r"\left(\begin{array}{rr}a&b\\c\end{array}\right)"),
            (r"\left<a\right>", r"\left\langle a\right\rangle"),
        ] {
            assert_eq!(read_latex(tex), LatexRead { nodes: parse_latex(same), unread: Vec::new() }, "{tex}");
        }
        for (tex, unread) in [
            (r"x % comment", "%"),
            (r"\text{5% of}", "%"),
            (r"a\over b\over c", r"\over"),
            (r"\matrix{a & b \\ c & d}", r"\matrix"),
            (r"x\limits_a", r"\limits"),
            (r"x^a^b", "^"),
            (r"x_a^b_c", "_"),
            (r"\sum_a_b x", "_"),
            (r"\begin{matrix}a\end{pmatrix}", r"\end{pmatrix}"),
        ] {
            assert_eq!(read_latex(tex).unread, [unread], "{tex}");
        }
        // All of it stays, and the sign: who types one means it.
        assert_eq!(parse_latex(r"\sum_a_b x"), parse_latex(r"{\sum_a}_b x"));
        assert_eq!(linear("x=5%"), "x=5%");
        // A bracket or a star that begins a line is not what `\\` or `\begin` takes.
        assert_eq!(linear(r"a \\[x] b"), "█(a@[x]b)");
        for first in ["[2pt]a", "[t]", "*a", "a"] {
            for second in ["[2pt]a", "*", "a"] {
                let rows = vec![vec![run(first)], vec![run(second)]];
                reads_back(&vec![MNode::EqArr { rows: rows.clone() }]);
                for col_jc in [Vec::new(), vec![ColJc::Left]] {
                    reads_back(&vec![MNode::Matrix { rows: rows.iter().map(|row| vec![row.clone()]).collect(), col_jc }]);
                }
            }
        }
        for part in [
            r"\bf",
            r"{\bf ",
            r"\over",
            r"{\over",
            r"\atop a",
            r"\\[",
            r"\\[2pt]",
            "\\\\[\u{e9}\u{4e0}]",
            r"\\*",
            "{}",
            "{}_a",
            r"\begin{matrix*}[r]",
        ] {
            let nodes = parse_latex(&format!("x{}", part.repeat(MAX_CHARS / part.len())));
            let _ = (to_latex(&nodes), crate::math::to_linear(&nodes));
        }
    }

    #[test]
    fn a_script_of_an_empty_group_begins_the_operand_of_an_operator() {
        for (tex, same) in [
            (r"\sum_{k=0}^n {}_nC_k x^k", r"\sum_{k=0}^n {{}_nC_k x^k}"),
            (r"\sum_i {}^tx_i y_i", r"\sum_i {{}^tx_i y_i}"),
            (r"\sum_i {}^tx_i+c", r"\sum_i {{}^tx_i}+c"),
            (r"\sum_a{}_b x", r"\sum_a {{}_b x}"),
            (r"\sum\limits_i^n {}^tx", r"\sum\limits_i^n {{}^tx}"),
            (r"\sum {}_ax", r"\sum {{}_ax}"),
            (r"\prod_i^n {}_ax", r"\prod_i^n {{}_ax}"),
            (r"\int_0^1 {}^tx dx", r"\int_0^1 {{}^tx dx}"),
            (r"\sum_i {}^{14}_6C", r"\sum_i {{}^{14}_6C}"),
            (r"\sum_i {}_a^b+c", r"\sum_i {{}_a^b}+c"),
            (r"\lim_n {}_nC_k x", r"\lim_n {{}_nC_k} x"),
            (r"\lim_n {}_a^bX_i", r"\lim_n {{}_a^bX_i}"),
            (r"\lim_n {}_a+c", r"\lim_n {{}_a}+c"),
            (r"\max_i {}^tx_i \leq c", r"\max_i {{}^tx_i}\leq c"),
            (r"\operatorname*{argmax}_x {}^tx", r"\operatorname*{argmax}_x {{}^tx}"),
            (r"\sin {}^tx", r"\sin {{}^tx}"),
            // It is that of an atom, and `\!` is nothing at all.
            (r"R^a{}_b", r"R^a_b"),
            (r"x{}^2", r"x^2"),
            (r"R_a{}_b", r"{R_a}_b"),
            (r"x\!^2", r"x^2"),
            (r"\left(a\right)\!^2", r"\left(a\right)^2"),
            (r"\sum\!_a x", r"\sum_a x"),
            (r"\sin\!^2x", r"\sin^2x"),
            (r"\sum_i x{}^2", r"\sum_i x^2"),
        ] {
            assert_eq!(read_latex(tex), LatexRead { nodes: parse_latex(same), unread: Vec::new() }, "{tex}");
            reads_back(&parse_latex(tex));
        }
        // The limits stay those that are given, and all after them is the operand.
        let n = parse_latex(r"\sum_{k=0}^n {}_nC_k x^k");
        let [MNode::Nary { sub, sup, e, .. }] = n.as_slice() else { panic!("{n:#?}") };
        assert_eq!((sub, sup, e.len()), (&vec![run("k=0")], &vec![run("n")], 3));
        let n = parse_latex(r"\sum_i {}^tx_i");
        assert!(matches!(n.as_slice(), [MNode::Nary { sup_hide: true, e, .. }] if e.len() == 2), "{n:#?}");
        for part in [r"\sum{}_a", r"\sum{}_a^b", r"\sin{}_a", r"\lim{}_a^b", r"\lim_a{}^b{", r"\sin{}^{"] {
            let nodes = parse_latex(&format!("x{}", part.repeat(MAX_CHARS / part.len())));
            let _ = (to_latex(&nodes), crate::math::to_linear(&nodes));
        }
    }
}
