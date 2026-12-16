use super::{ExternalImportSnippet, ExternalImportSnippetGroup};
use crate::error::FoldclipError;

/// Parses a Clipy `snippets.xml` UTF-8 document into ordered [`ExternalImportSnippetGroup`] items.
///
/// Strictly preserves leading and trailing whitespace, tabs, and newlines inside `<content>`.
///
/// # Errors
///
/// Returns [`FoldclipError::InvalidInput`] if the XML is malformed, contains invalid entities or
/// unclosed tags, or does not have `<folders>` as its root element.
pub fn parse_clipy_snippets_xml(
    xml: &str,
) -> Result<Vec<ExternalImportSnippetGroup>, FoldclipError> {
    let without_bom = xml.strip_prefix('\u{FEFF}').unwrap_or(xml);
    let normalized;
    let src = if without_bom.contains('\r') {
        normalized = normalize_line_endings(without_bom);
        normalized.as_str()
    } else {
        without_bom
    };

    let mut reader = XmlReader::new(src);
    reader.skip_prolog()?;

    if reader.is_eof() {
        return Err(FoldclipError::InvalidInput(
            "Clipy snippets.xml is empty; expected <folders> root element".to_owned(),
        ));
    }

    let (root_name, root_self_closing) = reader.read_open_tag()?;
    if root_name != "folders" {
        return Err(FoldclipError::InvalidInput(format!(
            "Clipy snippets.xml root element must be <folders>, found <{root_name}>"
        )));
    }

    let mut groups = Vec::new();
    if !root_self_closing {
        loop {
            reader.skip_ws_and_comments()?;
            if reader.starts_with("</") {
                reader.read_close_tag("folders")?;
                break;
            }
            if reader.is_eof() {
                return Err(FoldclipError::InvalidInput(
                    "unclosed <folders> element in Clipy snippets.xml".to_owned(),
                ));
            }
            let (tag_name, self_closing) = reader.read_open_tag()?;
            if tag_name == "folder" {
                let order = i32::try_from(groups.len() + 1).ok();
                if self_closing {
                    return Err(FoldclipError::InvalidInput(
                        "<folder> element is missing required <title>".to_owned(),
                    ));
                }
                groups.push(parse_folder_element(&mut reader, order)?);
            } else if !self_closing {
                reader.skip_element(&tag_name)?;
            }
        }
    }

    reader.skip_trailing()?;
    Ok(groups)
}

fn parse_folder_element(
    reader: &mut XmlReader<'_>,
    order: Option<i32>,
) -> Result<ExternalImportSnippetGroup, FoldclipError> {
    let mut title: Option<String> = None;
    let mut snippets = Vec::new();

    loop {
        reader.skip_ws_and_comments()?;
        if reader.starts_with("</") {
            reader.read_close_tag("folder")?;
            break;
        }
        if reader.is_eof() {
            return Err(FoldclipError::InvalidInput(
                "unclosed <folder> element in Clipy snippets.xml".to_owned(),
            ));
        }

        let (tag_name, self_closing) = reader.read_open_tag()?;
        match tag_name.as_str() {
            "title" => {
                let text = if self_closing {
                    String::new()
                } else {
                    reader.read_text_element("title")?
                };
                title = Some(text);
            }
            "snippets" => {
                if !self_closing {
                    parse_snippets_element(reader, &mut snippets)?;
                }
            }
            _ => {
                if !self_closing {
                    reader.skip_element(&tag_name)?;
                }
            }
        }
    }

    let name = title.ok_or_else(|| {
        FoldclipError::InvalidInput("<folder> element is missing required <title>".to_owned())
    })?;

    Ok(ExternalImportSnippetGroup {
        name,
        order,
        enabled: true,
        snippets,
    })
}

fn parse_snippets_element(
    reader: &mut XmlReader<'_>,
    out: &mut Vec<ExternalImportSnippet>,
) -> Result<(), FoldclipError> {
    loop {
        reader.skip_ws_and_comments()?;
        if reader.starts_with("</") {
            reader.read_close_tag("snippets")?;
            return Ok(());
        }
        if reader.is_eof() {
            return Err(FoldclipError::InvalidInput(
                "unclosed <snippets> element in Clipy snippets.xml".to_owned(),
            ));
        }

        let (tag_name, self_closing) = reader.read_open_tag()?;
        if tag_name == "snippet" {
            if self_closing {
                return Err(FoldclipError::InvalidInput(
                    "<snippet> element is missing required <title>".to_owned(),
                ));
            }
            let order = i32::try_from(out.len() + 1).ok();
            out.push(parse_snippet_element(reader, order)?);
        } else if !self_closing {
            reader.skip_element(&tag_name)?;
        }
    }
}

fn parse_snippet_element(
    reader: &mut XmlReader<'_>,
    order: Option<i32>,
) -> Result<ExternalImportSnippet, FoldclipError> {
    let mut title: Option<String> = None;
    let mut body: Option<String> = None;

    loop {
        reader.skip_ws_and_comments()?;
        if reader.starts_with("</") {
            reader.read_close_tag("snippet")?;
            break;
        }
        if reader.is_eof() {
            return Err(FoldclipError::InvalidInput(
                "unclosed <snippet> element in Clipy snippets.xml".to_owned(),
            ));
        }

        let (tag_name, self_closing) = reader.read_open_tag()?;
        match tag_name.as_str() {
            "title" => {
                let text = if self_closing {
                    String::new()
                } else {
                    reader.read_text_element("title")?
                };
                title = Some(text);
            }
            "content" => {
                let text = if self_closing {
                    String::new()
                } else {
                    reader.read_text_element("content")?
                };
                body = Some(text);
            }
            _ => {
                if !self_closing {
                    reader.skip_element(&tag_name)?;
                }
            }
        }
    }

    let title = title.ok_or_else(|| {
        FoldclipError::InvalidInput("<snippet> element is missing required <title>".to_owned())
    })?;
    let body = body.ok_or_else(|| {
        FoldclipError::InvalidInput("<snippet> element is missing required <content>".to_owned())
    })?;

    Ok(ExternalImportSnippet {
        title,
        body,
        order,
        enabled: true,
    })
}

fn normalize_line_endings(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            out.push('\n');
        } else {
            out.push(ch);
        }
    }
    out
}

struct XmlReader<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlReader<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn skip_prolog(&mut self) -> Result<(), FoldclipError> {
        loop {
            self.skip_ws();
            if self.starts_with("<?") {
                self.skip_until_delim("?>", "unclosed XML processing instruction")?;
            } else if self.starts_with("<!--") {
                self.skip_until_delim("-->", "unclosed XML comment")?;
            } else if self.starts_with("<!DOCTYPE") || self.starts_with("<!doctype") {
                self.skip_doctype()?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn skip_trailing(&mut self) -> Result<(), FoldclipError> {
        self.skip_ws_and_comments()?;
        if !self.is_eof() {
            return Err(FoldclipError::InvalidInput(
                "unexpected trailing content after </folders> in Clipy snippets.xml".to_owned(),
            ));
        }
        Ok(())
    }

    fn skip_ws_and_comments(&mut self) -> Result<(), FoldclipError> {
        loop {
            self.skip_ws();
            if self.starts_with("<!--") {
                self.skip_until_delim("-->", "unclosed XML comment")?;
            } else if self.starts_with("<?") {
                self.skip_until_delim("?>", "unclosed XML processing instruction")?;
            } else {
                return Ok(());
            }
        }
    }

    fn skip_until_delim(&mut self, delim: &str, err_msg: &str) -> Result<(), FoldclipError> {
        let Some(idx) = self.rest().find(delim) else {
            return Err(FoldclipError::InvalidInput(err_msg.to_owned()));
        };
        self.pos += idx + delim.len();
        Ok(())
    }

    fn skip_doctype(&mut self) -> Result<(), FoldclipError> {
        let mut quote: Option<char> = None;
        let mut bracket_depth = 0usize;
        while let Some(ch) = self.rest().chars().next() {
            self.pos += ch.len_utf8();
            if let Some(q) = quote {
                if ch == q {
                    quote = None;
                }
                continue;
            }
            match ch {
                '"' | '\'' => quote = Some(ch),
                '[' => bracket_depth += 1,
                ']' => bracket_depth = bracket_depth.saturating_sub(1),
                '>' if bracket_depth == 0 => return Ok(()),
                _ => {}
            }
        }
        Err(FoldclipError::InvalidInput(
            "unclosed <!DOCTYPE> declaration in Clipy snippets.xml".to_owned(),
        ))
    }

    fn read_open_tag(&mut self) -> Result<(String, bool), FoldclipError> {
        if !self.starts_with("<") || self.starts_with("</") || self.starts_with("<!") {
            return Err(FoldclipError::InvalidInput(
                "expected XML opening tag in Clipy snippets.xml".to_owned(),
            ));
        }
        self.pos += 1;

        let name = self.read_tag_name()?;
        let mut quote: Option<char> = None;
        let mut prev_was_slash = false;
        while let Some(ch) = self.rest().chars().next() {
            self.pos += ch.len_utf8();
            if let Some(q) = quote {
                if ch == q {
                    quote = None;
                }
                prev_was_slash = false;
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    prev_was_slash = false;
                }
                '<' => {
                    return Err(FoldclipError::InvalidInput(format!(
                        "unexpected '<' inside <{name}> tag"
                    )));
                }
                '>' => {
                    return Ok((name, prev_was_slash));
                }
                '/' => {
                    prev_was_slash = true;
                }
                c if c.is_ascii_whitespace() => {
                    // Preserve `prev_was_slash`? In XML `/>` cannot have whitespace between `/` and `>`.
                    prev_was_slash = false;
                }
                _ => {
                    prev_was_slash = false;
                }
            }
        }

        Err(FoldclipError::InvalidInput(format!(
            "unclosed <{name}> opening tag in Clipy snippets.xml"
        )))
    }

    fn read_close_tag(&mut self, expected: &str) -> Result<(), FoldclipError> {
        if !self.starts_with("</") {
            return Err(FoldclipError::InvalidInput(format!(
                "expected </{expected}> closing tag"
            )));
        }
        self.pos += 2;
        let name = self.read_tag_name()?;
        if name != expected {
            return Err(FoldclipError::InvalidInput(format!(
                "mismatched closing tag </{name}>, expected </{expected}>"
            )));
        }
        self.skip_ws();
        if !self.starts_with(">") {
            return Err(FoldclipError::InvalidInput(format!(
                "malformed closing tag </{expected}>"
            )));
        }
        self.pos += 1;
        Ok(())
    }

    fn read_tag_name(&mut self) -> Result<String, FoldclipError> {
        let start = self.pos;
        while let Some(ch) = self.rest().chars().next() {
            if ch.is_ascii_whitespace() || matches!(ch, '>' | '/' | '<') {
                break;
            }
            self.pos += ch.len_utf8();
        }
        let name = &self.src[start..self.pos];
        if name.is_empty() {
            return Err(FoldclipError::InvalidInput(
                "empty XML tag name in Clipy snippets.xml".to_owned(),
            ));
        }
        Ok(name.to_owned())
    }

    fn read_text_element(&mut self, tag_name: &str) -> Result<String, FoldclipError> {
        let mut out = String::new();
        loop {
            if self.is_eof() {
                return Err(FoldclipError::InvalidInput(format!(
                    "unclosed <{tag_name}> element in Clipy snippets.xml"
                )));
            }
            if self.starts_with("<![CDATA[") {
                self.pos += "<![CDATA[".len();
                let Some(end) = self.rest().find("]]>") else {
                    return Err(FoldclipError::InvalidInput(format!(
                        "unclosed CDATA section inside <{tag_name}>"
                    )));
                };
                out.push_str(&self.rest()[..end]);
                self.pos += end + "]]>".len();
            } else if self.starts_with("<!--") {
                self.skip_until_delim("-->", "unclosed XML comment")?;
            } else if self.starts_with("</") {
                self.read_close_tag(tag_name)?;
                return Ok(out);
            } else if self.starts_with("<") {
                return Err(FoldclipError::InvalidInput(format!(
                    "unexpected nested XML element inside <{tag_name}>"
                )));
            } else {
                let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
                let raw_chunk = &self.rest()[..next_lt];
                decode_xml_entities(raw_chunk, &mut out)?;
                self.pos += next_lt;
            }
        }
    }

    fn skip_element(&mut self, tag_name: &str) -> Result<(), FoldclipError> {
        let mut stack = vec![tag_name.to_owned()];
        while let Some(current) = stack.last().cloned() {
            if self.is_eof() {
                return Err(FoldclipError::InvalidInput(format!(
                    "unclosed <{current}> element in Clipy snippets.xml"
                )));
            }
            if self.starts_with("<![CDATA[") {
                self.pos += "<![CDATA[".len();
                self.skip_until_delim("]]>", "unclosed CDATA section")?;
            } else if self.starts_with("<!--") {
                self.skip_until_delim("-->", "unclosed XML comment")?;
            } else if self.starts_with("<?") {
                self.skip_until_delim("?>", "unclosed XML processing instruction")?;
            } else if self.starts_with("</") {
                self.read_close_tag(&current)?;
                stack.pop();
            } else if self.starts_with("<") {
                let (child, self_closing) = self.read_open_tag()?;
                if !self_closing {
                    stack.push(child);
                }
            } else {
                let next_lt = self.rest().find('<').unwrap_or(self.rest().len());
                self.pos += next_lt;
            }
        }
        Ok(())
    }
}

fn decode_xml_entities(raw: &str, out: &mut String) -> Result<(), FoldclipError> {
    if !raw.contains('&') {
        out.push_str(raw);
        return Ok(());
    }

    let mut cursor = raw;
    while let Some(amp_idx) = cursor.find('&') {
        out.push_str(&cursor[..amp_idx]);
        let after_amp = &cursor[amp_idx + 1..];
        let Some(semi_idx) = after_amp.find(';') else {
            return Err(FoldclipError::InvalidInput(
                "unterminated XML entity reference in Clipy snippets.xml".to_owned(),
            ));
        };
        let entity = &after_amp[..semi_idx];
        let decoded = decode_single_entity(entity)?;
        out.push(decoded);
        cursor = &after_amp[semi_idx + 1..];
    }
    out.push_str(cursor);
    Ok(())
}

fn decode_single_entity(entity: &str) -> Result<char, FoldclipError> {
    match entity {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            let hex = &entity[2..];
            let code = u32::from_str_radix(hex, 16).map_err(|_| {
                FoldclipError::InvalidInput(format!("invalid hex XML entity: &{entity};"))
            })?;
            non_null_unicode_scalar(code, entity)
        }
        _ if entity.starts_with('#') => {
            let dec = &entity[1..];
            let code = dec.parse::<u32>().map_err(|_| {
                FoldclipError::InvalidInput(format!("invalid numeric XML entity: &{entity};"))
            })?;
            non_null_unicode_scalar(code, entity)
        }
        _ => Err(FoldclipError::InvalidInput(format!(
            "unsupported XML entity reference: &{entity};"
        ))),
    }
}

fn non_null_unicode_scalar(code: u32, entity: &str) -> Result<char, FoldclipError> {
    if code == 0 {
        return Err(FoldclipError::InvalidInput(format!(
            "null XML character reference is not allowed: &{entity};"
        )));
    }
    char::from_u32(code).ok_or_else(|| {
        FoldclipError::InvalidInput(format!(
            "invalid Unicode code point in XML entity: &{entity};"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_leading_and_trailing_whitespace_and_entities() {
        let xml = concat!(
            "\u{FEFF}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n",
            "<folders>\r\n",
            "  <folder>\r\n",
            "    <title>Work &amp; Team</title>\r\n",
            "    <snippets>\r\n",
            "      <snippet>\r\n",
            "        <title>Indented &lt;1&gt;</title>\r\n",
            "        <content>  first &quot;line&quot;\r\n\tsecond\r\n  </content>\r\n",
            "      </snippet>\r\n",
            "    </snippets>\r\n",
            "  </folder>\r\n",
            "</folders>\r\n"
        );

        let groups = parse_clipy_snippets_xml(xml).expect("valid XML parses");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Work & Team");
        assert_eq!(groups[0].order, Some(1));
        assert_eq!(groups[0].snippets.len(), 1);
        assert_eq!(groups[0].snippets[0].title, "Indented <1>");
        assert_eq!(groups[0].snippets[0].body, "  first \"line\"\n\tsecond\n  ");
    }

    #[test]
    fn rejects_non_folders_root_and_unclosed_tags() {
        assert!(matches!(
            parse_clipy_snippets_xml("<plist><dict/></plist>"),
            Err(FoldclipError::InvalidInput(_))
        ));
        assert!(matches!(
            parse_clipy_snippets_xml("<folders><folder><title>A</title>"),
            Err(FoldclipError::InvalidInput(_))
        ));
    }
}
