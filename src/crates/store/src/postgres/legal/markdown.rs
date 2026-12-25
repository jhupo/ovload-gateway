use std::collections::{HashMap, HashSet};

use ovload_admin::model::identity_access::{IdentityError, IdentityResult};

pub(super) fn search_text(markdown: &str) -> IdentityResult<String> {
    let mut references = HashSet::new();
    let mut blocks = Vec::new();
    let mut prose = String::new();
    let mut fence = None;
    let mut in_list = false;
    let mut previous_quote_depth = 0;

    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        let (quote_depth, line) = unquote(line);
        if quote_depth != previous_quote_depth {
            blocks.push((false, std::mem::take(&mut prose)));
            in_list = false;
            previous_quote_depth = quote_depth;
        }
        let text = line.trim();
        let shallow = !has_code_indent(line);
        let unindented = !line.starts_with([' ', '\t']);
        if let Some((depth, marker, width)) = fence {
            if depth == quote_depth {
                let run = marker_width(text, marker);
                if shallow && run >= width && text[run..].is_empty() {
                    fence = None;
                } else {
                    blocks.push((true, line.to_owned()));
                }
                continue;
            }
            fence = None;
        }
        if shallow && let Some(marker @ (b'`' | b'~')) = text.bytes().next()
        {
            let width = marker_width(text, marker);
            if width >= 3 && (marker == b'~' || !text[width..].contains('`')) {
                blocks.push((false, std::mem::take(&mut prose)));
                if unindented {
                    in_list = false;
                }
                fence = Some((quote_depth, marker, width));
                continue;
            }
        }
        // Indentation can continue a list item instead of starting a code block.
        if !shallow && !in_list && prose.is_empty() && !text.is_empty() {
            blocks.push((true, line.to_owned()));
            continue;
        }
        let thematic_break = is_thematic_break(text);
        let body = if shallow || in_list {
            let body = block_body(text);
            let hashes = marker_width(body, b'#');
            if ((1..=6).contains(&hashes)
                && (body[hashes..].is_empty() || body[hashes..].starts_with([' ', '\t'])))
                || (!prose.is_empty()
                    && !text.is_empty()
                    && [b'-', b'=']
                        .iter()
                        .any(|&mark| marker_width(text, mark) == text.len()))
            {
                return Err(IdentityError::Invalid);
            }
            if !thematic_break && list_body(text) != text {
                blocks.push((false, std::mem::take(&mut prose)));
                in_list = true;
            } else if unindented && prose.is_empty() && !text.is_empty() {
                in_list = false;
            }
            body
        } else {
            text
        };
        if prose.is_empty()
            && let Some((label, target)) = body.strip_prefix('[').and_then(|s| s.split_once("]:"))
            && !label.trim().is_empty()
            && !label.contains(['[', ']'])
        {
            let continuation = if target.trim().is_empty() {
                lines.peek().copied().and_then(|next| {
                    let (depth, next) = unquote(next);
                    (depth == quote_depth && !next.trim().is_empty()).then_some(next)
                })
            } else {
                None
            };
            if let Some(url) = reference_target(continuation.unwrap_or(target)) {
                validate_link(url)?;
                references.insert(reference_key(label));
                if continuation.is_some() {
                    lines.next();
                }
                continue;
            }
        }
        if body.is_empty() || thematic_break {
            blocks.push((false, std::mem::take(&mut prose)));
        } else {
            if !prose.is_empty() {
                prose.push(' ');
            }
            prose.push_str(body);
        }
    }
    blocks.push((false, prose));

    let mut visible = String::new();
    for (literal, block) in blocks {
        if literal {
            visible.push_str(&block);
        } else {
            visible.push_str(&inline_text(&block, &references)?);
        }
        visible.push(' ');
    }
    let text = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(IdentityError::Invalid);
    }
    Ok(text)
}

fn is_thematic_break(line: &str) -> bool {
    let mut marks = line.bytes().filter(|b| !b.is_ascii_whitespace());
    let Some(mark @ (b'-' | b'*' | b'_')) = marks.next() else {
        return false;
    };
    marks.next() == Some(mark) && marks.next() == Some(mark) && marks.all(|b| b == mark)
}

fn block_body(mut line: &str) -> &str {
    loop {
        let body = list_body(unquote(line).1.trim_start());
        if body.len() == line.len() {
            return body;
        }
        line = body;
    }
}

fn unquote(mut line: &str) -> (usize, &str) {
    let mut depth = 0;
    while !has_code_indent(line)
        && let Some(rest) = line.trim_start_matches(' ').strip_prefix('>')
    {
        line = rest.strip_prefix(' ').unwrap_or(rest);
        depth += 1;
    }
    (depth, line)
}

fn has_code_indent(line: &str) -> bool {
    let content = line.trim_start_matches(' ');
    line.len() - content.len() >= 4 || content.starts_with('\t')
}

fn list_body(line: &str) -> &str {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let marker = match line.as_bytes().get(digits) {
        Some(b'-' | b'+' | b'*') if digits == 0 => 1,
        Some(b'.' | b')') if (1..=9).contains(&digits) => digits + 1,
        _ => return line,
    };
    let rest = &line[marker..];
    if rest.is_empty() || rest.starts_with([' ', '\t']) {
        rest.trim_start()
    } else {
        line
    }
}

fn marker_width(value: &str, marker: u8) -> usize {
    value.bytes().take_while(|&byte| byte == marker).count()
}

fn reference_key(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn split_destination(value: &str) -> Option<(&str, &str)> {
    let value = value.trim_start();
    if let Some(angle) = value.strip_prefix('<') {
        return angle.split_once('>');
    }
    let mut depth = 0;
    for (index, ch) in value.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(value.split_at(index)),
            ')' => depth -= 1,
            c if c.is_whitespace() && depth == 0 => return Some(value.split_at(index)),
            c if c.is_whitespace() => return None,
            _ => {}
        }
    }
    (depth == 0).then_some((value, ""))
}

fn after_title(value: &str) -> Option<&str> {
    let first = value.chars().next()?;
    let end = match first {
        '"' | '\'' => first,
        '(' => ')',
        _ => return None,
    };
    let mut escaped = false;
    for (offset, ch) in value[1..].char_indices() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        if ch == end {
            return Some(&value[offset + 2..]);
        }
        escaped = ch == '\\';
    }
    None
}

fn reference_target(value: &str) -> Option<&str> {
    let (url, tail) = split_destination(value)?;
    if !value.trim().is_empty()
        && (tail.trim().is_empty()
            || (tail.starts_with(char::is_whitespace) && after_title(tail.trim()) == Some("")))
    {
        return Some(url);
    }
    None
}

fn validate_link(value: &str) -> IdentityResult<()> {
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\\')
    {
        return Err(IdentityError::Invalid);
    }
    if value.is_empty()
        || value.starts_with('#')
        || value
            .strip_prefix('/')
            .is_some_and(|path| !path.starts_with(['/', '&']))
        || (value.split_once(':').is_some_and(|(scheme, rest)| {
            (rest.starts_with("//")
                && ["http", "https"].iter().any(|s| scheme.eq_ignore_ascii_case(s)))
                || (scheme.eq_ignore_ascii_case("mailto") && !rest.is_empty())
        }) && url::Url::parse(value).is_ok())
    {
        return Ok(());
    }
    Err(IdentityError::Invalid)
}

fn link_target(value: &str) -> Option<(&str, usize)> {
    let (url, tail) = split_destination(value.strip_prefix('(')?)?;
    let rest = if let Some(rest) = tail.trim_start().strip_prefix(')') {
        rest
    } else if tail.starts_with(char::is_whitespace) {
        after_title(tail.trim_start())?
            .trim_start()
            .strip_prefix(')')?
    } else {
        return None;
    };
    Some((url, value.len() - rest.len()))
}

fn inline_text(line: &str, references: &HashSet<String>) -> IdentityResult<String> {
    // Keep delimiter positions stable while stripping paired markup in place.
    let mut pieces: Vec<&str> = Vec::new();
    let mut entities = Vec::new();
    let mut brackets = Vec::new();
    let mut emphasis = HashMap::<char, Vec<usize>>::new();
    let mut cursor = 0;
    while let Some(ch) = line[cursor..].chars().next() {
        let start = cursor;
        cursor += ch.len_utf8();
        match ch {
            '\\' if line[cursor..].bytes().next().is_some_and(|b| b.is_ascii_punctuation()) => {
                cursor += 1;
                pieces.push(&line[start + 1..cursor]);
                continue;
            }
            '`' => {
                cursor = start + marker_width(&line[start..], b'`');
                if let Some((text, bytes)) = code_span(&line[cursor..], cursor - start) {
                    pieces.push(text);
                    cursor += bytes;
                    continue;
                }
            }
            '&' => {
                if let Some((value, bytes)) = character_reference(&line[cursor..]) {
                    entities.push((pieces.len(), value));
                    cursor += bytes;
                }
            }
            '!' if line[cursor..].starts_with('[') => return Err(IdentityError::Invalid),
            '<' => {
                if let Some(end) = line[cursor..].find('>').map(|offset| cursor + offset) {
                    let tag = &line[cursor..end];
                    if tag.split_once(':').is_some_and(|(scheme, _)| {
                        !scheme.is_empty()
                            && scheme
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
                    }) {
                        validate_link(tag)?;
                        pieces.push(tag);
                        cursor = end + 1;
                        continue;
                    }
                    if tag.contains('@')
                        && tag
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"@.+-_".contains(&b))
                    {
                        pieces.push(tag);
                        cursor = end + 1;
                        continue;
                    }
                    if looks_like_html(tag) {
                        return Err(IdentityError::Invalid);
                    }
                } else if looks_like_html(&line[cursor..]) {
                    return Err(IdentityError::Invalid);
                }
            }
            '[' => brackets.push((cursor, pieces.len())),
            ']' => {
                if let Some((label_start, piece)) = brackets.pop() {
                    if let Some((url, bytes)) = link_target(&line[cursor..]) {
                        validate_link(url)?;
                        cursor += bytes;
                    } else {
                        let label = &line[label_start..start];
                        let reference = line[cursor..]
                            .strip_prefix('[')
                            .and_then(|s| s.split_once(']'));
                        let key = reference.map_or(label, |(name, _)| {
                            if name.is_empty() { label } else { name }
                        });
                        if !references.contains(&reference_key(key)) {
                            pieces.push(&line[start..cursor]);
                            continue;
                        }
                        if let Some((name, _)) = reference {
                            cursor += name.len() + 2;
                        }
                    }
                    pieces[piece] = "";
                    continue;
                }
            }
            '*' | '_' | '~' => {
                cursor = start + marker_width(&line[start..], ch as u8);
                let before = line[..start].chars().next_back();
                let after = line[cursor..].chars().next();
                let word_underscore = ch == '_'
                    && before.is_some_and(char::is_alphanumeric)
                    && after.is_some_and(char::is_alphanumeric);
                let pending = emphasis.entry(ch).or_default();
                let mut remaining = cursor - start;
                if !word_underscore && before.is_some_and(|c| !c.is_whitespace()) {
                    while remaining > 0 && let Some(&piece) = pending.last() {
                        let paired = remaining.min(pieces[piece].len());
                        remaining -= paired;
                        pieces[piece] = &pieces[piece][..pieces[piece].len() - paired];
                        if pieces[piece].is_empty() {
                            pending.pop();
                        }
                    }
                }
                if remaining > 0 {
                    if !word_underscore && after.is_some_and(|c| !c.is_whitespace()) {
                        pending.push(pieces.len());
                    }
                    pieces.push(&line[cursor - remaining..cursor]);
                }
                continue;
            }
            _ => {}
        }
        pieces.push(&line[start..cursor]);
    }
    let mut visible = String::with_capacity(line.len());
    let mut entities = entities.into_iter().peekable();
    for (index, piece) in pieces.into_iter().enumerate() {
        if let Some((_, value)) = entities.next_if(|&(position, _)| position == index) {
            visible.push(value);
        } else {
            visible.push_str(piece);
        }
    }
    Ok(visible)
}

fn character_reference(text: &str) -> Option<(char, usize)> {
    let width = text
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'#')
        .count();
    if text.as_bytes().get(width) != Some(&b';') {
        return None;
    }
    let value = match &text[..width] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        reference => {
            let number = reference.strip_prefix('#')?;
            let (digits, radix) = number
                .strip_prefix(['x', 'X'])
                .map_or((number, 10), |hex| (hex, 16));
            match u32::from_str_radix(digits, radix).ok()? {
                0 => '\u{fffd}',
                scalar => char::from_u32(scalar)?,
            }
        }
    };
    Some((value, width + 1))
}

fn code_span(value: &str, width: usize) -> Option<(&str, usize)> {
    let mut tail = 0;
    while let Some(offset) = value[tail..].find('`') {
        let end = tail + offset;
        let run = marker_width(&value[end..], b'`');
        tail = end + run;
        if run == width {
            return Some((&value[..end], tail));
        }
    }
    None
}

fn looks_like_html(value: &str) -> bool {
    value
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b"/!?".contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_visible_text_without_formatting_or_link_targets() {
        assert_eq!(
            search_text(concat!(
                "Terms **and** _conditions_ for `accounts`.\n\n",
                "See [the **policy**](/legal/usage-policy).\n\n",
                "Read [more][ref] about **public *accounts***.\n\n",
                "[ref]: https://example.com",
            ))
            .unwrap(),
            "Terms and conditions for accounts. See the policy. Read more about public accounts."
        );
    }

    #[test]
    fn rejects_unsupported_markup() {
        for markdown in [
            "<div>Terms</div>",
            "<!-- hidden -->",
            "![Terms](/terms.png)",
            "![Terms][image]\n\n[image]: /terms.png",
            "## Terms",
            "Terms\n===",
            "> - ### Terms",
            "- > ## Terms",
            "[Terms](javascript:alert(1))",
            "[Terms](//example.com)",
            "[Terms][ref]\n\n[ref]: ftp://example.com",
            "<ftp://example.com>",
            "[Terms](/terms <img src=x>)",
            "<div\nTerms",
            "---",
            "[Terms][ref]\n\n[ref]:\n  ftp://example.com",
        ] {
            assert!(
                matches!(search_text(markdown), Err(IdentityError::Invalid)),
                "{markdown}"
            );
        }
    }

    #[test]
    fn code_spans_do_not_cross_list_item_boundaries() {
        for markdown in [
            "- `open\n- ![image](/image.png)\n- close`",
            "- `open\n  - <div>HTML</div>\n  - close`",
            "1. `open\n2. [link](ftp://example.com)\n3. close`",
        ] {
            assert!(matches!(search_text(markdown), Err(IdentityError::Invalid)));
        }
        assert_eq!(
            search_text("- `a\n  <div>`\n- Next item").unwrap(),
            "a <div> Next item"
        );
    }

    #[test]
    fn decodes_character_references_only_in_prose() {
        assert_eq!(
            search_text(concat!(
                "Terms &amp; conditions: &lt;tag&gt; &quot;terms&quot; &apos;&#39; ",
                "&#9731; &#x1F600; &#xD800; &unknown; `&amp;` \\&amp;",
            ))
            .unwrap(),
            "Terms & conditions: <tag> \"terms\" '' \u{2603} \u{1f600} &#xD800; &unknown; &amp; &amp;"
        );
    }

    #[test]
    fn indexes_indented_code_without_treating_it_as_a_heading() {
        assert_eq!(
            search_text("    ## Literal heading\n\t&amp;\n\nVisible text").unwrap(),
            "## Literal heading &amp; Visible text"
        );
        assert!(matches!(
            search_text("   ## Heading"),
            Err(IdentityError::Invalid)
        ));
        assert!(matches!(
            search_text("- Item\n\n    ![image](/image.png)"),
            Err(IdentityError::Invalid)
        ));
    }

    #[test]
    fn preserves_code_literals_and_allows_supported_links() {
        assert_eq!(
            search_text(concat!(
                "`<div>` [contact](mailto:help@example.com) [section](#usage) ",
                "[terms](</legal/terms> \"Terms (current)\").\n\n",
                "```md\n## Literal heading\n![example](file.png)\n```",
            ))
            .unwrap(),
            "<div> contact section terms. ## Literal heading ![example](file.png)"
        );
    }
}
