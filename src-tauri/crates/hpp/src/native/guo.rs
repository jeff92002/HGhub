// Guo's parser exposes text nodes in document order. Flatten the tree before
// crossing QuickJS so a deeply nested page never recurses on the native stack.
use crate::{PluginError, Result};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};

const BYTE_LIMIT: usize = 8 * 1024 * 1024;
const NODE_LIMIT: usize = 32 * 1024;

pub(super) fn html_rows(html: &str) -> Result<String> {
    let limit = || PluginError::invalid("小果 HTML 資源預算超限");
    if html.len() > BYTE_LIMIT
        || html.matches('<').take(2 * NODE_LIMIT + 1).count() > 2 * NODE_LIMIT
    {
        return Err(limit());
    }
    let document = dom_query::Document::from(html);
    let mut pending = vec![(None::<usize>, document.root())];
    let mut output = Vec::from(b"[".as_slice());
    let mut count = 0usize;
    while let Some((parent, node)) = pending.pop() {
        let mut entry = Map::new();
        if node.is_element() {
            entry.insert(
                "tag".into(),
                json!(node.node_name().unwrap_or_default().as_ref()),
            );
            let attrs: Map<String, Value> = node
                .attrs()
                .iter()
                .map(|a| (a.name.local.to_string(), json!(a.value.as_ref())))
                .collect();
            if !attrs.is_empty() {
                entry.insert("attrs".into(), Value::Object(attrs));
            }
        } else if node.is_text() {
            entry.insert("text".into(), json!(node.text().as_ref()));
        } else if parent.is_some() {
            continue;
        }
        if count > 0 {
            output.push(b',');
        }
        serde_json::to_writer(&mut output, &(parent, entry))
            .map_err(|_| PluginError::internal("小果 HTML 資料轉換失敗"))?;
        if output.len() > BYTE_LIMIT || count >= NODE_LIMIT {
            return Err(limit());
        }
        for child in node.children_it(true) {
            if count + pending.len() >= NODE_LIMIT {
                return Err(limit());
            }
            pending.push((Some(count), child));
        }
        count += 1;
    }
    output.push(b']');
    String::from_utf8(output).map_err(|_| PluginError::internal("小果 HTML 字元編碼錯誤"))
}

pub(super) fn gzip(data: Vec<u8>, encode: bool) -> Result<Vec<u8>> {
    let invalid = || PluginError::invalid("gzip 內容無效或超出 8 MiB");
    if data.len() > BYTE_LIMIT {
        return Err(invalid());
    }
    let bytes = if encode {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&data).map_err(|_| invalid())?;
        encoder.finish().map_err(|_| invalid())?
    } else {
        let mut output = Vec::new();
        flate2::read::MultiGzDecoder::new(data.as_slice())
            .take((BYTE_LIMIT + 1) as u64)
            .read_to_end(&mut output)
            .map_err(|_| invalid())?;
        output
    };
    if bytes.len() > BYTE_LIMIT {
        return Err(invalid());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guo_tree_preserves_text_and_attributes_in_order() {
        let rows: Vec<(Option<usize>, Value)> =
            serde_json::from_str(&html_rows("<p>before<b id='nested'>中</b>after</p>").unwrap())
                .unwrap();
        let p = rows
            .iter()
            .position(|(_, node)| node["tag"] == "p")
            .unwrap();
        let immediate: Vec<_> = rows
            .iter()
            .filter(|(parent, _)| *parent == Some(p))
            .map(|(_, node)| node)
            .collect();
        assert_eq!(immediate[0]["text"], "before");
        assert_eq!(immediate[1]["attrs"]["id"], "nested");
        assert_eq!(immediate[2]["text"], "after");
    }

    #[test]
    fn guo_gzip_checks_limits_and_integrity() {
        let data = b"fixture".repeat(20);
        assert_eq!(
            gzip(gzip(data.clone(), true).unwrap(), false).unwrap(),
            data
        );
        assert!(gzip(vec![1, 2, 3], false).is_err());
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&vec![0; BYTE_LIMIT + 1]).unwrap();
        assert!(gzip(encoder.finish().unwrap(), false).is_err());
    }
}
