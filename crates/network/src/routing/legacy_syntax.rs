use super::legacy_normalize::normalize;
use anyhow::{Context, ensure};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Node {
    Statement(Vec<String>),
    Block(Vec<String>, Vec<Node>),
}

// Rule boundaries and order remain significant; table object ordering and constant-set order do not.
pub(crate) fn fingerprint(input: &str) -> anyhow::Result<Vec<Node>> {
    ensure!(
        input.len() <= 4 * 1024 * 1024,
        "legacy firewall proof exceeds size limit"
    );
    let tokens = tokenize(input)?;
    let mut index = 0;
    let mut nodes = parse(&tokens, &mut index, false)?;
    ensure!(index == tokens.len(), "trailing legacy firewall syntax");
    let implied = nodes
        .iter()
        .filter_map(|node| match node {
            Node::Statement(words)
                if words.len() == 4 && words[0] == "add" && words[1] == "table" =>
            {
                Some(vec!["table".into(), words[2].clone(), words[3].clone()])
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for header in implied {
        if !nodes
            .iter()
            .any(|node| matches!(node, Node::Block(existing, _) if existing == &header))
        {
            nodes.push(Node::Block(header, Vec::new()));
        }
    }
    nodes.retain(|node| {
        !matches!(node, Node::Statement(words) if words.len() == 4
        && matches!(words[0].as_str(), "add" | "flush") && words[1] == "table"
        && matches!(words[2].as_str(), "netdev" | "inet"))
    });
    ensure!(nodes.iter().all(|node| matches!(node, Node::Block(header, _) if header.len() == 3 && header[0] == "table" && matches!(header[1].as_str(), "netdev" | "inet"))), "unknown legacy firewall command");
    nodes.sort();
    Ok(nodes)
}

fn tokenize(input: &str) -> anyhow::Result<Vec<String>> {
    let mut output = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\n' {
            output.push(";".into());
            continue;
        }
        if character.is_ascii_whitespace() {
            continue;
        }
        ensure!(
            character.is_ascii() && !matches!(character, '#' | '\\'),
            "unknown legacy firewall lexical construct"
        );
        if character == '"' {
            let mut word = String::from("\"");
            let mut closed = false;
            for character in chars.by_ref() {
                ensure!(
                    character.is_ascii() && !matches!(character, '\n' | '\r' | '\\'),
                    "escaped legacy firewall string is unsupported"
                );
                word.push(character);
                if character == '"' {
                    closed = true;
                    break;
                }
            }
            ensure!(closed, "unterminated legacy firewall string");
            output.push(word);
            continue;
        }
        if matches!(character, '{' | '}' | ';' | ',' | '=' | '!') {
            let mut token = character.to_string();
            if matches!(character, '=' | '!') && chars.next_if_eq(&'=').is_some() {
                token.push('=');
            }
            output.push(token);
            continue;
        }
        let mut word = character.to_string();
        while let Some(character) = chars.next_if(|character| {
            !character.is_ascii_whitespace()
                && !matches!(character, '{' | '}' | ';' | ',' | '=' | '!' | '"')
        }) {
            ensure!(
                character.is_ascii() && !matches!(character, '#' | '\\'),
                "unknown legacy firewall token"
            );
            word.push(character);
        }
        output.push(word);
        ensure!(
            output.len() <= 65_536,
            "legacy firewall proof exceeds token limit"
        );
    }
    Ok(output)
}

fn parse(tokens: &[String], index: &mut usize, nested: bool) -> anyhow::Result<Vec<Node>> {
    let mut nodes = Vec::new();
    let mut words = Vec::new();
    while let Some(token) = tokens.get(*index) {
        *index += 1;
        match token.as_str() {
            ";" => {
                if !words.is_empty() {
                    nodes.push(Node::Statement(normalize(std::mem::take(&mut words))?));
                }
            }
            "}" => {
                ensure!(
                    nested && words.is_empty(),
                    "unbalanced legacy firewall block"
                );
                return Ok(nodes);
            }
            "{" if matches!(
                words.first().map(String::as_str),
                Some("table" | "chain" | "set")
            ) =>
            {
                let header = std::mem::take(&mut words);
                ensure!(
                    matches!(
                        (header[0].as_str(), header.len()),
                        ("table", 3) | ("chain", 2) | ("set", 2)
                    ),
                    "unknown legacy firewall declaration"
                );
                let mut body = parse(tokens, index, true)?;
                if header[0] == "table" {
                    ensure!(body.iter().all(|node| matches!(node, Node::Block(header, _) if matches!(header[0].as_str(), "chain" | "set"))
                        || matches!(node, Node::Statement(words) if words.len() == 2 && words[0] == "comment")), "unknown legacy table object");
                    body.sort();
                } else if header[0] == "set" {
                    if body.iter().any(|node| matches!(node, Node::Statement(words) if words.first().is_some_and(|word| word == "timeout"))) {
                        body.retain(|node| !matches!(node, Node::Statement(words) if words == &["flags", "timeout"]));
                    }
                    body.sort();
                }
                nodes.push(Node::Block(header, body));
            }
            "{" => {
                let mut members = vec![Vec::new()];
                let mut closed = false;
                while let Some(token) = tokens.get(*index) {
                    *index += 1;
                    match token.as_str() {
                        ";" => {}
                        "{" => anyhow::bail!("nested legacy constant set is unsupported"),
                        "," => members.push(Vec::new()),
                        "}" => {
                            closed = true;
                            break;
                        }
                        _ => members
                            .last_mut()
                            .ok_or_else(|| anyhow::anyhow!("missing legacy set member"))?
                            .push(token.clone()),
                    }
                }
                ensure!(
                    closed && members.iter().all(|member| !member.is_empty()),
                    "invalid legacy constant set"
                );
                for member in &mut members {
                    *member = normalize(std::mem::take(member))?;
                }
                members.sort();
                members.dedup();
                words.push("{".into());
                for (position, member) in members.into_iter().enumerate() {
                    if position > 0 {
                        words.push(",".into());
                    }
                    words.extend(member);
                }
                words.push("}".into());
            }
            _ => words.push(token.clone()),
        }
    }
    ensure!(!nested, "unterminated legacy firewall block");
    if !words.is_empty() {
        nodes.push(Node::Statement(normalize(words)?));
    }
    Ok(nodes)
}

pub(crate) fn ensure_matches(expected: &str, observed: &str) -> anyhow::Result<()> {
    let expected = fingerprint(expected).context("rendered legacy firewall syntax")?;
    let observed = fingerprint(observed).context("observed legacy firewall syntax")?;
    ensure!(
        expected == observed,
        "legacy firewall differs from the saved policy and authorized ports: {}",
        first_difference(&expected, &observed, "").unwrap_or_default()
    );
    Ok(())
}

// Report one bounded mismatch without weakening rule order, boundaries, or unknown-object checks.
fn first_difference(expected: &[Node], observed: &[Node], path: &str) -> Option<String> {
    for index in 0..expected.len().max(observed.len()) {
        let (expected, observed) = (expected.get(index), observed.get(index));
        if expected == observed {
            continue;
        }
        if let (Some(Node::Block(left, expected)), Some(Node::Block(right, observed))) =
            (expected, observed)
            && left == right
        {
            return first_difference(expected, observed, &format!("{path} {}", summary(left)));
        }
        let describe = |node: Option<&Node>| match node {
            Some(Node::Statement(words)) => summary(words),
            Some(Node::Block(header, _)) => format!("object {}", summary(header)),
            None => "<absent>".into(),
        };
        return Some(format!(
            "{} item {index}: expected [{}], observed [{}]",
            path.trim(),
            describe(expected),
            describe(observed)
        ));
    }
    None
}

fn summary(words: &[String]) -> String {
    words
        .iter()
        .flat_map(|word| word.chars().chain(std::iter::once(' ')))
        .take(512)
        .collect::<String>()
        .trim_end()
        .to_owned()
}
