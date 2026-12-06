//! Minimal mutable DOM built on html5ever's rcdom, plus a CSS selector engine
//! sufficient for the selectors used by the Novel Hunter site parsers.
//!
//! The extension relies on `querySelector`/`querySelectorAll` and on mutating
//! nodes.  `markup5ever_rcdom` gives us a mutable tree; this module adds the
//! querying and clean XHTML serialization we need for EPUB output.

use std::cell::RefCell;
use std::rc::Rc;

use html5ever::tendril::TendrilSink;
use html5ever::{Attribute, LocalName, QualName, parse_document};
pub use markup5ever_rcdom::Handle;
use markup5ever_rcdom::{Node, NodeData, RcDom};

// ---------------------------------------------------------------------------
// Construction helpers
// ---------------------------------------------------------------------------

pub fn create_element(tag: &str) -> Handle {
    Node::new(NodeData::Element {
        name: QualName::new(None, html5ever::ns!(html), LocalName::from(tag)),
        attrs: RefCell::new(Vec::new()),
        template_contents: RefCell::new(None),
        mathml_annotation_xml_integration_point: false,
    })
}

pub fn create_text(text: &str) -> Handle {
    Node::new(NodeData::Text {
        contents: RefCell::new(text.into()),
    })
}

pub fn tag_name(node: &Handle) -> Option<String> {
    match &node.data {
        NodeData::Element { name, .. } => Some(name.local.to_string().to_ascii_lowercase()),
        _ => None,
    }
}

pub fn is_element(node: &Handle) -> bool {
    matches!(node.data, NodeData::Element { .. })
}

pub fn is_text(node: &Handle) -> bool {
    matches!(node.data, NodeData::Text { .. })
}

pub fn text_of_text_node(node: &Handle) -> Option<String> {
    match &node.data {
        NodeData::Text { contents } => Some(contents.borrow().to_string()),
        _ => None,
    }
}

pub fn attr(node: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return None;
    };
    let wanted = name.to_ascii_lowercase();
    attrs
        .borrow()
        .iter()
        .find(|a| a.name.local.to_string().eq_ignore_ascii_case(&wanted))
        .map(|a| a.value.to_string())
}

pub fn has_attr(node: &Handle, name: &str) -> bool {
    attr(node, name).is_some()
}

pub fn set_attr(node: &Handle, name: &str, value: &str) {
    let NodeData::Element { attrs, .. } = &node.data else {
        return;
    };
    let mut list = attrs.borrow_mut();
    if let Some(existing) = list
        .iter_mut()
        .find(|a| a.name.local.to_string().eq_ignore_ascii_case(name))
    {
        existing.value = value.into();
    } else {
        list.push(Attribute {
            name: QualName::new(None, html5ever::ns!(), LocalName::from(name)),
            value: value.into(),
        });
    }
}

pub fn remove_attr(node: &Handle, name: &str) {
    let NodeData::Element { attrs, .. } = &node.data else {
        return;
    };
    attrs
        .borrow_mut()
        .retain(|a| !a.name.local.to_string().eq_ignore_ascii_case(name));
}

pub fn attrs_of(node: &Handle) -> Vec<(String, String)> {
    let NodeData::Element { attrs, .. } = &node.data else {
        return Vec::new();
    };
    attrs
        .borrow()
        .iter()
        .map(|a| (a.name.local.to_string(), a.value.to_string()))
        .collect()
}

pub fn class_list(node: &Handle) -> Vec<String> {
    attr(node, "class")
        .map(|c| c.split_ascii_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

pub fn has_class(node: &Handle, class: &str) -> bool {
    class_list(node).iter().any(|c| c == class)
}

pub fn parent(node: &Handle) -> Option<Handle> {
    node.parent.take().and_then(|weak| {
        node.parent.set(Some(weak.clone()));
        weak.upgrade()
    })
}

pub fn children(node: &Handle) -> Vec<Handle> {
    node.children.borrow().clone()
}

pub fn element_children(node: &Handle) -> Vec<Handle> {
    node.children
        .borrow()
        .iter()
        .filter(|c| is_element(c))
        .cloned()
        .collect()
}

/// All element descendants of `node` in document order (the node itself excluded).
pub fn descendants(node: &Handle) -> Vec<Handle> {
    let mut out = Vec::new();
    collect_descendants(node, &mut out);
    out
}

fn collect_descendants(node: &Handle, out: &mut Vec<Handle>) {
    let kids = children(node);
    for kid in kids {
        if is_element(&kid) {
            out.push(kid.clone());
        }
        collect_descendants(&kid, out);
    }
}

pub fn ancestors(node: &Handle) -> Vec<Handle> {
    let mut out = Vec::new();
    let mut current = parent(node);
    while let Some(p) = current {
        out.push(p.clone());
        current = parent(&p);
    }
    out
}

/// Deep clone of a node subtree, detached from any parent.
pub fn clone_node(node: &Handle) -> Handle {
    let cloned = match &node.data {
        NodeData::Document => Node::new(NodeData::Document),
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => Node::new(NodeData::Doctype {
            name: name.clone(),
            public_id: public_id.clone(),
            system_id: system_id.clone(),
        }),
        NodeData::Text { contents } => Node::new(NodeData::Text {
            contents: RefCell::new(contents.borrow().clone()),
        }),
        NodeData::Comment { contents } => Node::new(NodeData::Comment {
            contents: contents.clone(),
        }),
        NodeData::Element { name, attrs, .. } => Node::new(NodeData::Element {
            name: name.clone(),
            attrs: RefCell::new(attrs.borrow().clone()),
            template_contents: RefCell::new(None),
            mathml_annotation_xml_integration_point: false,
        }),
        NodeData::ProcessingInstruction { target, contents } => {
            Node::new(NodeData::ProcessingInstruction {
                target: target.clone(),
                contents: contents.clone(),
            })
        }
    };
    for kid in children(node) {
        append_child_unchecked(&cloned, clone_node(&kid));
    }
    cloned
}

fn append_child_unchecked(parent: &Handle, child: Handle) {
    child.parent.set(Some(Rc::downgrade(parent)));
    parent.children.borrow_mut().push(child);
}

pub fn detach(node: &Handle) {
    if let Some(p) = parent(node) {
        p.children.borrow_mut().retain(|c| !Rc::ptr_eq(c, node));
        node.parent.set(None);
    }
}

/// Remove a node (and its subtree) from the document.
pub fn remove(node: &Handle) {
    detach(node);
}

pub fn remove_by<F: Fn(&Handle) -> bool>(root: &Handle, predicate: F) {
    // Collect first so we don't mutate while traversing.
    let mut doomed = Vec::new();
    collect_matching(root, &predicate, &mut doomed);
    for node in doomed {
        remove(&node);
    }
}

fn collect_matching<F: Fn(&Handle) -> bool>(node: &Handle, predicate: &F, out: &mut Vec<Handle>) {
    let kids = children(node);
    for kid in kids {
        if is_element(&kid) && predicate(&kid) {
            out.push(kid.clone());
        }
        collect_matching(&kid, predicate, out);
    }
}

pub fn append_child(parent: &Handle, child: Handle) {
    detach(&child);
    append_child_unchecked(parent, child);
}

pub fn prepend_child(parent: &Handle, child: Handle) {
    detach(&child);
    child.parent.set(Some(Rc::downgrade(parent)));
    parent.children.borrow_mut().insert(0, child);
}

pub fn insert_child_at(parent: &Handle, index: usize, child: Handle) {
    detach(&child);
    child.parent.set(Some(Rc::downgrade(parent)));
    let len = parent.children.borrow().len();
    parent.children.borrow_mut().insert(index.min(len), child);
}

/// Replace `old` with `new` (which may be a fragment-less element).
pub fn replace_node(old: &Handle, new: Handle) {
    let Some(p) = parent(old) else {
        return;
    };
    let index = p.children.borrow().iter().position(|c| Rc::ptr_eq(c, old));
    detach(old);
    if let Some(index) = index {
        insert_child_at(&p, index, new);
    } else {
        append_child(&p, new);
    }
}

/// Move all children of `from` to the end of `to`.
pub fn move_children(from: &Handle, to: &Handle) {
    let kids: Vec<Handle> = from.children.borrow_mut().drain(..).collect();
    for kid in kids {
        kid.parent.set(Some(Rc::downgrade(to)));
        to.children.borrow_mut().push(kid);
    }
}

pub fn text_content(node: &Handle) -> String {
    let mut out = String::new();
    collect_text(node, &mut out);
    out
}

fn ensure_plain_newline(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn write_plain(node: &Handle, out: &mut String) {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow()),
        NodeData::Element { name, .. } => {
            let tag = name.local.to_string().to_ascii_lowercase();
            if tag == "br" {
                out.push('\n');
                return;
            }
            if tag == "img" || tag == "image" || tag == "script" || tag == "style" {
                return;
            }
            let block = matches!(
                tag.as_str(),
                "p" | "div"
                    | "section"
                    | "article"
                    | "main"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "li"
                    | "ul"
                    | "ol"
                    | "blockquote"
                    | "pre"
                    | "tr"
                    | "table"
                    | "figure"
                    | "figcaption"
                    | "header"
                    | "footer"
            );
            if block {
                ensure_plain_newline(out);
            }
            for kid in children(node) {
                write_plain(&kid, out);
            }
            if block {
                ensure_plain_newline(out);
                if matches!(
                    tag.as_str(),
                    "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "pre"
                ) {
                    out.push('\n');
                }
            }
        }
        _ => {}
    }
}

/// Convert a DOM subtree into readable plain text (paragraphs separated by
/// blank lines), suitable for a `.txt` export.
pub fn to_plain_text(node: &Handle) -> String {
    let mut raw = String::new();
    write_plain(node, &mut raw);
    let mut lines: Vec<String> = Vec::new();
    for line in raw.replace("\r\n", "\n").split('\n') {
        let line = line.trim();
        if line.is_empty() {
            if lines.last().map(|last| !last.is_empty()).unwrap_or(false) {
                lines.push(String::new());
            }
        } else {
            let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
            lines.push(collapsed);
        }
    }
    while lines.last().map(|line| line.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

fn collect_text(node: &Handle, out: &mut String) {
    let kids = children(node);
    for kid in kids {
        match &kid.data {
            NodeData::Text { contents } => out.push_str(&contents.borrow()),
            NodeData::Element { .. } => collect_text(&kid, out),
            _ => {}
        }
    }
}

/// True when the subtree has no visible text and no embedded image.
pub fn is_visibly_empty(node: &Handle) -> bool {
    if let Some(tag) = tag_name(node) {
        if tag == "img" || tag == "image" || tag == "svg" || tag == "video" || tag == "audio" {
            return false;
        }
    }
    if is_text(node) {
        return text_of_text_node(node)
            .map(|t| t.trim().is_empty())
            .unwrap_or(true);
    }
    if node.children.borrow().iter().any(|c| !is_visibly_empty(c)) {
        return false;
    }
    text_content(node).trim().is_empty()
}

// ---------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

#[derive(Clone, Debug)]
enum AttrOp {
    Exists,
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Clone, Debug)]
enum Simple {
    Tag(String),
    Id(String),
    Class(String),
    Attr {
        name: String,
        op: AttrOp,
        value: String,
        case_insensitive: bool,
    },
    Not(Vec<Complex>),
    Has(Vec<Complex>),
    Is(Vec<Complex>),
    FirstChild,
    LastChild,
    OnlyChild,
    Empty,
    Root,
    NthChild(i32, i32),
    Contains(String),
}

#[derive(Clone, Debug)]
struct Complex {
    /// (combinator joining this group to the previous group, simple selectors)
    parts: Vec<(Combinator, Vec<Simple>)>,
}

impl Complex {
    fn matches(&self, node: &Handle, idx: usize) -> bool {
        let (combinator, simples) = &self.parts[idx];
        if !simples.iter().all(|s| matches_simple(node, s)) {
            return false;
        }
        if idx == 0 {
            return true;
        }
        match combinator {
            Combinator::Child => parent(node)
                .map(|p| self.matches(&p, idx - 1))
                .unwrap_or(false),
            Combinator::Descendant => ancestors(node).iter().any(|p| self.matches(p, idx - 1)),
            Combinator::Adjacent => previous_element_sibling(node)
                .map(|p| self.matches(&p, idx - 1))
                .unwrap_or(false),
            Combinator::Sibling => previous_element_siblings(node)
                .iter()
                .any(|p| self.matches(p, idx - 1)),
        }
    }

    fn matches_node(&self, node: &Handle) -> bool {
        self.matches(node, self.parts.len() - 1)
    }
}

fn previous_element_siblings(node: &Handle) -> Vec<Handle> {
    let Some(p) = parent(node) else {
        return Vec::new();
    };
    let kids = p.children.borrow();
    let mut out = Vec::new();
    for kid in kids.iter() {
        if Rc::ptr_eq(kid, node) {
            break;
        }
        if is_element(kid) {
            out.push(kid.clone());
        }
    }
    out
}

fn previous_element_sibling(node: &Handle) -> Option<Handle> {
    previous_element_siblings(node).pop()
}

fn element_sibling_index(node: &Handle) -> Option<(usize, usize)> {
    let p = parent(node)?;
    let kids: Vec<Handle> = p
        .children
        .borrow()
        .iter()
        .filter(|c| is_element(c))
        .cloned()
        .collect();
    let index = kids.iter().position(|c| Rc::ptr_eq(c, node))?;
    Some((index + 1, kids.len()))
}

fn matches_simple(node: &Handle, simple: &Simple) -> bool {
    let Some(tag) = tag_name(node) else {
        return false;
    };
    match simple {
        Simple::Tag(name) => name == "*" || tag == *name,
        Simple::Id(id) => attr(node, "id").as_deref() == Some(id.as_str()),
        Simple::Class(class) => has_class(node, class),
        Simple::Attr {
            name,
            op,
            value,
            case_insensitive,
        } => {
            let Some(actual) = attr(node, name) else {
                return false;
            };
            let (actual_cmp, value_cmp) = if *case_insensitive {
                (actual.to_lowercase(), value.to_lowercase())
            } else {
                (actual.clone(), value.clone())
            };
            match op {
                AttrOp::Exists => true,
                AttrOp::Equals => actual_cmp == value_cmp,
                AttrOp::Includes => actual_cmp
                    .split_ascii_whitespace()
                    .any(|part| part == value_cmp),
                AttrOp::DashMatch => {
                    actual_cmp == value_cmp || actual_cmp.starts_with(&format!("{value_cmp}-"))
                }
                AttrOp::Prefix => actual_cmp.starts_with(&value_cmp),
                AttrOp::Suffix => actual_cmp.ends_with(&value_cmp),
                AttrOp::Substring => actual_cmp.contains(&value_cmp),
            }
        }
        Simple::Not(list) => !list.iter().any(|c| c.matches(node, c.parts.len() - 1)),
        Simple::Is(list) => list.iter().any(|c| c.matches(node, c.parts.len() - 1)),
        Simple::Has(list) => {
            let inner = descendants(node);
            inner
                .iter()
                .any(|d| list.iter().any(|c| c.matches(d, c.parts.len() - 1)))
        }
        Simple::FirstChild => element_sibling_index(node)
            .map(|(index, _)| index == 1)
            .unwrap_or(false),
        Simple::LastChild => element_sibling_index(node)
            .map(|(index, len)| index == len)
            .unwrap_or(false),
        Simple::OnlyChild => element_sibling_index(node)
            .map(|(_, len)| len == 1)
            .unwrap_or(false),
        Simple::NthChild(a, b) => {
            let Some((index, _)) = element_sibling_index(node) else {
                return false;
            };
            nth_matches(*a, *b, index as i32)
        }
        Simple::Empty => {
            let kids = children(node);
            kids.iter().all(|c| match &c.data {
                NodeData::Text { contents } => contents.borrow().trim().is_empty(),
                NodeData::Comment { .. } => true,
                _ => false,
            })
        }
        Simple::Root => parent(node).map(|p| !is_element(&p)).unwrap_or(true),
        Simple::Contains(text) => text_content(node)
            .to_ascii_lowercase()
            .contains(&text.to_ascii_lowercase()),
    }
}

fn nth_matches(a: i32, b: i32, index: i32) -> bool {
    if a == 0 {
        return index == b;
    }
    let diff = index - b;
    diff % a == 0 && diff / a >= 0
}

struct SelParser<'a> {
    input: &'a [u8],
    pos: usize,
}

#[derive(Debug)]
enum Tok {
    Simple(Simple),
    Combinator(Combinator),
}

impl<'a> SelParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input: input.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')) {
            self.pos += 1;
        }
        self.pos != start
    }

    fn parse_list(&mut self) -> Vec<Complex> {
        let mut list = Vec::new();
        loop {
            self.skip_ws();
            if self.peek().is_none() {
                break;
            }
            if let Some(complex) = self.parse_complex() {
                if !complex.parts.is_empty() {
                    list.push(complex);
                }
            }
            self.skip_ws();
            if self.peek() == Some(b',') {
                self.pos += 1;
            } else {
                break;
            }
        }
        list
    }

    fn parse_complex(&mut self) -> Option<Complex> {
        let mut tokens: Vec<Tok> = Vec::new();
        loop {
            let had_ws = self.skip_ws();
            match self.peek() {
                None | Some(b',') => break,
                Some(b'>') => {
                    self.pos += 1;
                    tokens.push(Tok::Combinator(Combinator::Child));
                    continue;
                }
                Some(b'+') => {
                    self.pos += 1;
                    tokens.push(Tok::Combinator(Combinator::Adjacent));
                    continue;
                }
                Some(b'~') => {
                    self.pos += 1;
                    tokens.push(Tok::Combinator(Combinator::Sibling));
                    continue;
                }
                _ => {}
            }
            if had_ws && !matches!(tokens.last(), Some(Tok::Combinator(_))) {
                if !tokens.is_empty() {
                    tokens.push(Tok::Combinator(Combinator::Descendant));
                }
            }
            let simple = self.parse_simple()?;
            tokens.push(Tok::Simple(simple));
        }

        let mut parts: Vec<(Combinator, Vec<Simple>)> = Vec::new();
        let mut group: Vec<Simple> = Vec::new();
        let mut combinator = Combinator::Descendant;
        for token in tokens {
            match token {
                Tok::Simple(simple) => group.push(simple),
                Tok::Combinator(c) => {
                    if !group.is_empty() {
                        parts.push((combinator, std::mem::take(&mut group)));
                    }
                    combinator = c;
                }
            }
        }
        if !group.is_empty() {
            parts.push((combinator, group));
        }
        if parts.is_empty() {
            None
        } else {
            Some(Complex { parts })
        }
    }

    fn parse_simple(&mut self) -> Option<Simple> {
        match self.peek()? {
            b'#' => {
                self.pos += 1;
                Some(Simple::Id(self.parse_ident()))
            }
            b'.' => {
                self.pos += 1;
                Some(Simple::Class(self.parse_ident()))
            }
            b'[' => {
                self.pos += 1;
                Some(self.parse_attr())
            }
            b':' => {
                self.pos += 1;
                let name = self.parse_ident().to_ascii_lowercase();
                let inner = if self.peek() == Some(b'(') {
                    let start = self.pos + 1;
                    let mut depth = 1;
                    self.pos += 1;
                    while let Some(c) = self.bump() {
                        match c {
                            b'(' => depth += 1,
                            b')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(
                        String::from_utf8_lossy(&self.input[start..self.pos.saturating_sub(1)])
                            .to_string(),
                    )
                } else {
                    None
                };
                self.make_pseudo(&name, inner)
            }
            b'*' => {
                self.pos += 1;
                Some(Simple::Tag("*".to_string()))
            }
            _ => {
                let name = self.parse_ident();
                if name.is_empty() {
                    return None;
                }
                Some(Simple::Tag(name.to_ascii_lowercase()))
            }
        }
    }

    fn parse_ident(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c >= 0x80 {
                out.push(c as char);
                self.pos += 1;
            } else if c == b'\\' {
                self.pos += 1;
                if let Some(next) = self.bump() {
                    out.push(next as char);
                }
            } else {
                break;
            }
        }
        out
    }

    fn parse_attr(&mut self) -> Simple {
        self.skip_ws();
        let name = self.parse_ident().to_ascii_lowercase();
        self.skip_ws();
        let mut op = AttrOp::Exists;
        let mut value = String::new();
        let mut case_insensitive = false;

        let c = self.peek();
        if matches!(c, Some(b'=' | b'~' | b'|' | b'^' | b'$' | b'*')) {
            let first = self.bump().unwrap();
            if first == b'=' {
                op = AttrOp::Equals;
            } else if self.peek() == Some(b'=') {
                self.pos += 1;
                op = match first {
                    b'~' => AttrOp::Includes,
                    b'|' => AttrOp::DashMatch,
                    b'^' => AttrOp::Prefix,
                    b'$' => AttrOp::Suffix,
                    _ => AttrOp::Substring,
                };
            }
            self.skip_ws();
            value = self.parse_attr_value();
            self.skip_ws();
            if matches!(self.peek(), Some(b'i' | b'I')) {
                self.pos += 1;
                case_insensitive = true;
            }
        }
        // consume to closing bracket
        while let Some(c) = self.peek() {
            self.pos += 1;
            if c == b']' {
                break;
            }
        }
        Simple::Attr {
            name,
            op,
            value,
            case_insensitive,
        }
    }

    fn parse_attr_value(&mut self) -> String {
        match self.peek() {
            Some(q @ (b'"' | b'\'')) => {
                self.pos += 1;
                let mut out = String::new();
                while let Some(c) = self.bump() {
                    if c == q {
                        break;
                    }
                    out.push(c as char);
                }
                out
            }
            _ => {
                let mut out = String::new();
                while let Some(c) = self.peek() {
                    if matches!(c, b']' | b' ' | b'\t' | b'\n' | b'\r') {
                        break;
                    }
                    out.push(c as char);
                    self.pos += 1;
                }
                out
            }
        }
    }

    fn make_pseudo(&self, name: &str, inner: Option<String>) -> Option<Simple> {
        match name {
            "not" => {
                let list = parse_selector_list(inner.as_deref()?);
                Some(Simple::Not(list))
            }
            "has" => {
                let list = parse_selector_list(inner.as_deref()?);
                Some(Simple::Has(list))
            }
            "is" | "where" => {
                let list = parse_selector_list(inner.as_deref()?);
                Some(Simple::Is(list))
            }
            "first-child" => Some(Simple::FirstChild),
            "last-child" => Some(Simple::LastChild),
            "only-child" => Some(Simple::OnlyChild),
            "empty" => Some(Simple::Empty),
            "root" => Some(Simple::Root),
            "nth-child" => {
                let (a, b) = parse_nth(inner.as_deref()?)?;
                Some(Simple::NthChild(a, b))
            }
            "contains" => {
                let mut text = inner.unwrap_or_default();
                if (text.starts_with('"') && text.ends_with('"'))
                    || (text.starts_with('\'') && text.ends_with('\''))
                {
                    text = text[1..text.len().saturating_sub(1)].to_string();
                }
                Some(Simple::Contains(text))
            }
            _ => None,
        }
    }
}

fn parse_nth(expr: &str) -> Option<(i32, i32)> {
    let expr = expr.trim().to_ascii_lowercase().replace(' ', "");
    if expr == "odd" {
        return Some((2, 1));
    }
    if expr == "even" {
        return Some((2, 0));
    }
    if let Ok(n) = expr.parse::<i32>() {
        return Some((0, n));
    }
    let (a_part, b_part) = expr.split_once('n')?;
    let a = match a_part {
        "" | "+" => 1,
        "-" => -1,
        other => other.parse::<i32>().ok()?,
    };
    let b = if b_part.is_empty() {
        0
    } else {
        b_part.replace('+', "").parse::<i32>().ok()?
    };
    Some((a, b))
}

fn parse_selector_list(input: &str) -> Vec<Complex> {
    let mut parser = SelParser::new(input);
    parser.parse_list()
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

pub struct Document {
    pub dom: RcDom,
    pub url: Option<url::Url>,
}

impl Document {
    pub fn parse(html: &str, url: Option<url::Url>) -> Self {
        let dom = parse_document(RcDom::default(), Default::default()).one(html);
        Document { dom, url }
    }

    pub fn root(&self) -> Handle {
        self.dom.document.clone()
    }

    pub fn document_element(&self) -> Option<Handle> {
        self.dom
            .document
            .children
            .borrow()
            .iter()
            .find(|c| is_element(c))
            .cloned()
    }

    pub fn head(&self) -> Option<Handle> {
        self.document_element()
            .and_then(|html| self.element_by_tag(&html, "head"))
    }

    pub fn body(&self) -> Option<Handle> {
        self.document_element()
            .and_then(|html| self.element_by_tag(&html, "body"))
    }

    fn element_by_tag(&self, root: &Handle, tag: &str) -> Option<Handle> {
        descendants(root).into_iter().find(|n| {
            tag_name(n)
                .map(|t| t.eq_ignore_ascii_case(tag))
                .unwrap_or(false)
        })
    }

    pub fn select_all(&self, selector: &str) -> Vec<Handle> {
        let complexes = parse_selector_list(selector);
        if complexes.is_empty() {
            return Vec::new();
        }
        let root = self.root();
        self.query_in(&root, &complexes)
    }

    pub fn select_first(&self, selector: &str) -> Option<Handle> {
        self.select_all(selector).into_iter().next()
    }

    /// `querySelectorAll` semantics: descendants of `root` only, not root itself.
    pub fn select_all_in(&self, root: &Handle, selector: &str) -> Vec<Handle> {
        let complexes = parse_selector_list(selector);
        if complexes.is_empty() {
            return Vec::new();
        }
        self.query_in(root, &complexes)
    }

    pub fn select_first_in(&self, root: &Handle, selector: &str) -> Option<Handle> {
        self.select_all_in(root, selector).into_iter().next()
    }

    fn query_in(&self, root: &Handle, complexes: &[Complex]) -> Vec<Handle> {
        let mut out = Vec::new();
        for node in descendants(root) {
            if complexes.iter().any(|c| c.matches_node(&node)) {
                out.push(node);
            }
        }
        out
    }

    pub fn get_elements_by_tag(&self, root: &Handle, tag: &str) -> Vec<Handle> {
        descendants(root)
            .into_iter()
            .filter(|n| {
                tag_name(n)
                    .map(|t| t.eq_ignore_ascii_case(tag))
                    .unwrap_or(false)
            })
            .collect()
    }

    pub fn base_url(&self) -> Option<url::Url> {
        if let Some(base) = self.select_first("base[href]") {
            if let Some(href) = attr(&base, "href") {
                if let Some(url) = self.url.as_ref().and_then(|u| u.join(&href).ok()) {
                    return Some(url);
                }
            }
        }
        self.url.clone()
    }
}

// ---------------------------------------------------------------------------
// XHTML serialization
// ---------------------------------------------------------------------------

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const ALLOWED_ATTRS: &[&str] = &[
    "alt",
    "align",
    "border",
    "cellpadding",
    "cellspacing",
    "cite",
    "class",
    "colspan",
    "datetime",
    "dir",
    "height",
    "href",
    "id",
    "lang",
    "rowspan",
    "span",
    "src",
    "start",
    "style",
    "title",
    "valign",
    "value",
    "width",
];

pub fn escape_xml_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{00A0}' => out.push('\u{00A0}'),
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn escape_xml_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// Serialize the children of `node` as XHTML fragment.
pub fn serialize_children_xhtml(node: &Handle) -> String {
    let mut out = String::new();
    for kid in children(node) {
        serialize_node(&kid, &mut out);
    }
    out
}

pub fn serialize_node_xhtml(node: &Handle) -> String {
    let mut out = String::new();
    serialize_node(node, &mut out);
    out
}

fn serialize_node(node: &Handle, out: &mut String) {
    match &node.data {
        NodeData::Text { contents } => out.push_str(&escape_xml_text(&contents.borrow())),
        NodeData::Comment { .. } => {}
        NodeData::Doctype { .. } | NodeData::ProcessingInstruction { .. } => {}
        NodeData::Document => {
            for kid in children(node) {
                serialize_node(&kid, out);
            }
        }
        NodeData::Element { name, attrs, .. } => {
            let tag = name.local.to_string().to_ascii_lowercase();
            if matches!(
                tag.as_str(),
                "script"
                    | "style"
                    | "noscript"
                    | "iframe"
                    | "form"
                    | "input"
                    | "button"
                    | "select"
                    | "textarea"
            ) {
                return;
            }
            out.push('<');
            out.push_str(&tag);
            for (name, value) in attrs
                .borrow()
                .iter()
                .map(|a| (a.name.local.to_string(), a.value.to_string()))
            {
                let lower = name.to_ascii_lowercase();
                if lower.starts_with("on") || lower == "xmlns" || lower.starts_with("xmlns:") {
                    continue;
                }
                if !ALLOWED_ATTRS.contains(&lower.as_str()) {
                    continue;
                }
                out.push(' ');
                out.push_str(&lower);
                out.push_str("=\"");
                out.push_str(&escape_xml_attr(&value));
                out.push('"');
            }
            if VOID_TAGS.contains(&tag.as_str()) {
                out.push_str("/>");
                return;
            }
            out.push('>');
            for kid in children(node) {
                serialize_node(&kid, out);
            }
            out.push_str("</");
            out.push_str(&tag);
            out.push('>');
        }
    }
}

pub fn set_text(node: &Handle, text: &str) {
    if let NodeData::Text { contents } = &node.data {
        *contents.borrow_mut() = text.into();
    }
}

/// Replace `node` by its children.
pub fn unwrap_node(node: &Handle) {
    let Some(p) = parent(node) else {
        return;
    };
    let idx = p
        .children
        .borrow()
        .iter()
        .position(|c| Rc::ptr_eq(c, node))
        .unwrap_or(0);
    let kids: Vec<Handle> = node.children.borrow_mut().drain(..).collect();
    for kid in &kids {
        kid.parent.set(Some(Rc::downgrade(&p)));
    }
    let mut parent_children = p.children.borrow_mut();
    if idx > parent_children.len() {
        parent_children.extend(kids);
    } else {
        parent_children.splice(idx..idx, kids);
    }
    node.parent.set(None);
}

pub fn insert_child_before(parent: &Handle, reference: &Handle, child: Handle) {
    let index = parent
        .children
        .borrow()
        .iter()
        .position(|c| Rc::ptr_eq(c, reference))
        .unwrap_or(0);
    insert_child_at(parent, index, child);
}

pub fn is_ancestor_of(ancestor: &Handle, node: &Handle) -> bool {
    ancestors(node).iter().any(|a| Rc::ptr_eq(a, ancestor))
}

pub fn has_tag(node: &Handle, tag: &str) -> bool {
    tag_name(node)
        .map(|t| t.eq_ignore_ascii_case(tag))
        .unwrap_or(false)
}

pub fn first_child(node: &Handle) -> Option<Handle> {
    node.children.borrow().first().cloned()
}

pub fn last_child(node: &Handle) -> Option<Handle> {
    node.children.borrow().last().cloned()
}

#[cfg(test)]
mod tests {

    use super::*;

    fn doc(html: &str) -> Document {
        Document::parse(html, None)
    }

    #[test]
    fn parses_and_selects() {
        let d = doc(
            r#"<html><body><div id="c" class="a b"><p>one</p><p class="x">two</p><a href="/x">go</a></div></body></html>"#,
        );
        assert_eq!(d.select_all("p").len(), 2);
        assert_eq!(d.select_all("div.a.b").len(), 1);
        assert_eq!(
            d.select_first("p.x").map(|n| text_content(&n)),
            Some("two".into())
        );
        assert_eq!(d.select_all("#c > p").len(), 2);
        assert_eq!(d.select_all("div p:not(.x)").len(), 1);
        assert_eq!(d.select_all("a[href^='/']").len(), 1);
        assert_eq!(d.select_all("p:first-child").len(), 1);
        assert_eq!(d.select_all("p:nth-child(2)").len(), 1);
    }

    #[test]
    fn serializes_xhtml() {
        let d = doc(
            r#"<body><p class="x">a &amp; b<br></p><img src="a.png" alt=""><script>x</script></body>"#,
        );
        let body = d.body().unwrap();
        let html = serialize_children_xhtml(&body);
        assert!(html.contains("<p class=\"x\">a &amp; b<br/></p>"), "{html}");
        assert!(html.contains("<img src=\"a.png\" alt=\"\"/>"), "{html}");
        assert!(!html.contains("script"), "{html}");
    }

    #[test]
    fn plain_text_output() {
        let d = doc(r#"<body><p>a &amp; b</p><p>c</p></body>"#);
        let body = d.body().unwrap();
        assert_eq!(to_plain_text(&body), "a & b\n\nc");
    }

    #[test]
    fn mutations() {
        let d = doc(r#"<body><div id="c"><p>a</p><p>b</p></div></body>"#);
        let p = d.select_first("p").unwrap();
        remove(&p);
        assert_eq!(d.select_all("p").len(), 1);
        let content = d.select_first("#c").unwrap();
        let h1 = create_element("h1");
        append_child(&h1, create_text("Title"));
        prepend_child(&content, h1);
        assert!(serialize_children_xhtml(&content).starts_with("<h1>Title</h1>"));
    }
}
