use std::time::SystemTime;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Object {
    pub key: String,
    pub size: u64,
    pub modified: SystemTime,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Page {
    pub objects: Vec<Object>,
    pub prefixes: Vec<String>,
    pub next: Option<String>,
}

pub(super) fn parse_page(xml: &str) -> Option<Page> {
    let whole = xml.contains("<ListBucketResult")
        && xml.trim_end().ends_with("</ListBucketResult>")
        && ["Contents", "CommonPrefixes", "IsTruncated"]
            .iter()
            .all(|tag| {
                xml.matches(&format!("<{tag}>")).count()
                    == xml.matches(&format!("</{tag}>")).count()
            });
    if !whole {
        return None;
    }
    let mut page = Page::default();
    for block in blocks(xml, "Contents") {
        let modified = text(block, "LastModified")?
            .parse::<jiff::Timestamp>()
            .ok()
            .and_then(|stamp| SystemTime::try_from(stamp).ok())?;
        page.objects.push(Object {
            key: text(block, "Key")?,
            size: text(block, "Size")?.parse().ok()?,
            modified,
        });
    }
    for block in blocks(xml, "CommonPrefixes") {
        page.prefixes.push(text(block, "Prefix")?);
    }
    let truncated = match text(xml, "IsTruncated").as_deref() {
        Some("true") => true,
        Some("false") | None => false,
        Some(_) => return None,
    };
    if truncated {
        page.next = Some(text(xml, "NextContinuationToken").filter(|token| !token.is_empty())?);
    }
    Some(page)
}

pub(super) fn error_code(xml: &str) -> Option<String> {
    blocks(xml, "Error")
        .next()
        .and_then(|block| text(block, "Code"))
}

fn blocks<'a>(xml: &'a str, tag: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut rest = xml;
    std::iter::from_fn(move || {
        let start = rest.find(&open)? + open.len();
        let end = start + rest[start..].find(&close)?;
        let block = &rest[start..end];
        rest = &rest[end + close.len()..];
        Some(block)
    })
}

fn text(xml: &str, tag: &str) -> Option<String> {
    blocks(xml, tag).next().and_then(unescape)
}

fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find(';')? + at;
        let entity = &rest[at + 1..end];
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    entity.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(code)?
            }
        };
        out.push(decoded);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}
