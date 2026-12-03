//! What one include file asks the guides for, read from the part of Recyclarr's YAML
//! the includes the plugin ships use.
//!
//! An include names guide quality profiles by `trash_id` under `quality_profiles`, each
//! with its `reset_unmatched_scores`, and custom format groups under
//! `custom_format_groups`: `add`, each by `trash_id` with what it `select`s and
//! `exclude`s, and `skip`. Anything else changes what Recyclarr syncs in a way this
//! reading does not follow, so it is refused by name rather than passed over: an answer
//! that leaves part of the configuration out would be wrong.

/// One block of YAML as this reading holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    /// Nothing under a key.
    Empty,
    /// A plain value.
    Scalar(String),
    /// Keys in order, each with what it holds.
    Map(Vec<(String, Node)>),
    /// Items in order.
    List(Vec<Node>),
}

/// One line that carries something: its indent and its text, comment gone.
#[derive(Debug, Clone, Copy)]
struct Line<'a> {
    indent: usize,
    text: &'a str,
}

/// A custom format group the include adds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Added {
    /// The group's `trash_id`.
    pub trash_id: String,
    /// The optional custom formats it turns on, by `trash_id`.
    pub select: Vec<String>,
    /// The default custom formats it turns off, by `trash_id`.
    pub exclude: Vec<String>,
}

/// What an include asks the guides for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Include {
    /// Each guide quality profile, by `trash_id`.
    pub profiles: Vec<String>,
    /// Each custom format group added.
    pub added: Vec<Added>,
    /// Each default custom format group skipped, by `trash_id`.
    pub skipped: Vec<String>,
}

/// What `text`, an include file, asks the guides for.
///
/// # Errors
///
/// Says what it holds that this reading does not follow.
pub fn read(text: &str) -> Result<Include, String> {
    let lines = lines(text);
    let mut at = 0;
    let top = match block(&lines, &mut at, 0)? {
        Node::Map(top) => top,
        Node::Empty => return Ok(Include::default()),
        _ => return Err("an include that is not a map is not read".to_owned()),
    };
    if let Some(left) = lines.get(at) {
        return Err(format!("{:?} is not read", left.text));
    }
    let mut include = Include::default();
    for (key, node) in top {
        match key.as_str() {
            "quality_definition" => {}
            "quality_profiles" => include.profiles = profiles(node)?,
            "custom_format_groups" => groups(node, &mut include)?,
            other => return Err(format!("{other} is not read")),
        }
    }
    Ok(include)
}

/// Each guide quality profile `node` names by `trash_id`.
fn profiles(node: Node) -> Result<Vec<String>, String> {
    items(node, "quality_profiles")?
        .into_iter()
        .map(|item| {
            let mut trash_id = None;
            for (key, value) in entries(item, "a quality profile")? {
                match key.as_str() {
                    "trash_id" => trash_id = Some(scalar(value, "trash_id")?),
                    "reset_unmatched_scores" => {}
                    other => return Err(format!("a quality profile's {other} is not read")),
                }
            }
            trash_id.ok_or_else(|| "a quality profile without a trash_id is not read".to_owned())
        })
        .collect()
}

/// The groups `node` adds and skips, into `include`.
fn groups(node: Node, include: &mut Include) -> Result<(), String> {
    for (key, value) in entries(node, "custom_format_groups")? {
        match key.as_str() {
            "add" => {
                include.added = items(value, "add")?
                    .into_iter()
                    .map(added)
                    .collect::<Result<_, _>>()?;
            }
            "skip" => include.skipped = scalars(value, "skip")?,
            other => return Err(format!("custom_format_groups' {other} is not read")),
        }
    }
    Ok(())
}

/// One group `item` adds.
fn added(item: Node) -> Result<Added, String> {
    let mut group = Added::default();
    for (key, value) in entries(item, "a custom format group")? {
        match key.as_str() {
            "trash_id" => group.trash_id = scalar(value, "trash_id")?,
            "select" => group.select = scalars(value, "select")?,
            "exclude" => group.exclude = scalars(value, "exclude")?,
            other => return Err(format!("a custom format group's {other} is not read")),
        }
    }
    if group.trash_id.is_empty() {
        return Err("a custom format group without a trash_id is not read".to_owned());
    }
    Ok(group)
}

/// The items of `node`, a list or nothing, under `key`.
fn items(node: Node, key: &str) -> Result<Vec<Node>, String> {
    match node {
        Node::Empty => Ok(Vec::new()),
        Node::List(items) => Ok(items),
        _ => Err(format!("{key} is not a list")),
    }
}

/// The entries of `node`, a map or nothing, read as `what`.
fn entries(node: Node, what: &str) -> Result<Vec<(String, Node)>, String> {
    match node {
        Node::Empty => Ok(Vec::new()),
        Node::Map(entries) => Ok(entries),
        _ => Err(format!("{what} is not a map")),
    }
}

/// The plain value of `node` under `key`.
fn scalar(node: Node, key: &str) -> Result<String, String> {
    match node {
        Node::Scalar(value) => Ok(value),
        _ => Err(format!("{key} is not a plain value")),
    }
}

/// The plain values listed under `key`.
fn scalars(node: Node, key: &str) -> Result<Vec<String>, String> {
    items(node, key)?
        .into_iter()
        .map(|item| scalar(item, key))
        .collect()
}

/// Every line of `text` that carries something, its comment and trailing space gone.
fn lines(text: &str) -> Vec<Line<'_>> {
    text.lines()
        .filter_map(|line| {
            let body = line.trim_start();
            let indent = line.len() - body.len();
            let body = if body.starts_with('#') {
                ""
            } else {
                body.find(" #")
                    .map_or(body, |at| body.get(..at).unwrap_or(body))
            };
            let body = body.trim_end();
            (!body.is_empty()).then_some(Line { indent, text: body })
        })
        .collect()
}

/// The text after a list item's dash, where `text` is a list item.
fn item(text: &str) -> Option<&str> {
    if text == "-" {
        Some("")
    } else {
        text.strip_prefix("- ")
    }
}

/// The block of lines at `indent` from `at` on: a list where the first is an item,
/// otherwise a map.
fn block(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Result<Node, String> {
    match lines.get(*at) {
        None => Ok(Node::Empty),
        Some(line) if line.indent != indent => Err(format!("{:?} is not read", line.text)),
        Some(line) if item(line.text).is_some() => list(lines, at, indent),
        Some(_) => map(lines, at, indent, None),
    }
}

/// The list items at `indent` from `at` on.
fn list(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Result<Node, String> {
    let mut items = Vec::new();
    while let Some(line) = lines.get(*at).filter(|line| line.indent == indent) {
        let Some(rest) = item(line.text) else {
            break;
        };
        *at += 1;
        if rest.is_empty() {
            items.push(nested(lines, at, indent)?);
        } else if let Some(entry) = entry(rest)? {
            let column = indent + line.text.len() - rest.len();
            items.push(map(lines, at, column, Some(entry))?);
        } else {
            items.push(Node::Scalar(plain(rest)?));
        }
    }
    Ok(Node::List(items))
}

/// The map entries at `indent` from `at` on, after `first` where an item's dash carried
/// it.
fn map(
    lines: &[Line<'_>],
    at: &mut usize,
    indent: usize,
    first: Option<(String, Option<String>)>,
) -> Result<Node, String> {
    let mut entries = Vec::new();
    let mut pending = first;
    loop {
        let (key, value) = if let Some(entry) = pending.take() {
            entry
        } else {
            let Some(line) = lines
                .get(*at)
                .filter(|line| line.indent == indent && item(line.text).is_none())
            else {
                break;
            };
            *at += 1;
            entry(line.text)?.ok_or_else(|| format!("{:?} is not read", line.text))?
        };
        let node = match value {
            Some(value) => Node::Scalar(value),
            None => under(lines, at, indent)?,
        };
        entries.push((key, node));
    }
    Ok(Node::Map(entries))
}

/// What a key at `indent` holds on the lines after it: a deeper block, a list at the
/// same indent, or nothing.
fn under(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Result<Node, String> {
    match lines.get(*at) {
        Some(next) if next.indent == indent && item(next.text).is_some() => list(lines, at, indent),
        _ => nested(lines, at, indent),
    }
}

/// The block deeper than `indent` from `at` on, or nothing where the next line is not
/// deeper.
fn nested(lines: &[Line<'_>], at: &mut usize, indent: usize) -> Result<Node, String> {
    match lines.get(*at) {
        Some(next) if next.indent > indent => block(lines, at, next.indent),
        _ => Ok(Node::Empty),
    }
}

/// The key of `text` and its value, none where it has none on this line; none at all
/// where `text` is not a key.
fn entry(text: &str) -> Result<Option<(String, Option<String>)>, String> {
    if let Some(key) = text.strip_suffix(':') {
        return Ok(Some((key.trim().to_owned(), None)));
    }
    let Some((key, value)) = text.split_once(": ") else {
        return Ok(None);
    };
    Ok(Some((key.trim().to_owned(), Some(plain(value.trim())?))))
}

/// `value` as a plain scalar, its quotes gone; refused where it is anything YAML reads
/// otherwise.
fn plain(value: &str) -> Result<String, String> {
    let unquoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote));
    if let Some(unquoted) = unquoted {
        return Ok(unquoted.to_owned());
    }
    if value.starts_with(['[', '{', '&', '*', '!', '|', '>', '%', '@', '`']) {
        return Err(format!("{value:?} is not read"));
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests;
