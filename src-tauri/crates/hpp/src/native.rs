use crate::{
    wire::{Transfer, MAX_TRANSFER_NODES},
    PluginError, Result,
};
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, KeyIvInit, StreamCipher};
use base64::Engine;
use rsa::{pkcs1::DecodeRsaPublicKey, pkcs8::DecodePublicKey, PublicKey};
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::HashMap;
mod guo;
mod logs;
pub(crate) use logs::validation_log;
pub use logs::Logs;
const PLUGIN_MEMORY_LIMIT: usize = 64 * 1024 * 1024;
const HTML_NATIVE_MEMORY_LIMIT: usize = 16 * 1024 * 1024;
pub(crate) const QUICKJS_MEMORY_LIMIT: usize = PLUGIN_MEMORY_LIMIT - HTML_NATIVE_MEMORY_LIMIT;
const MAX_HTML_DOCUMENTS: usize = 16;
const MAX_HTML_HANDLES: usize = 16 * 1024;
const MAX_HTML_SELECTION_RESULTS: usize = 4 * 1024;
const HTML_DOCUMENT_BASE_CHARGE: usize = 64 * 1024;
const HTML_HANDLE_CHARGE: usize = 128;

pub struct Native {
    pub logs: Logs,
    docs: HashMap<u64, (String, dom_query::Document, usize)>,
    nodes: HashMap<u64, (u64, dom_query::NodeId)>,
    node_handles: HashMap<(u64, dom_query::NodeId), u64>,
    native_bytes: usize,
    next: u64,
}
impl Native {
    pub fn new(logs: Logs) -> Self {
        Self {
            logs,
            docs: HashMap::new(),
            nodes: HashMap::new(),
            node_handles: HashMap::new(),
            native_bytes: 0,
            next: 0,
        }
    }
    pub fn clear(&mut self, scope: &str) {
        self.docs.retain(|_, (s, _, _)| s != scope);
        self.nodes.retain(|_, (d, _)| self.docs.contains_key(d));
        self.node_handles
            .retain(|(d, _), _| self.docs.contains_key(d));
        self.native_bytes = self
            .docs
            .values()
            .map(|(_, _, charge)| charge)
            .sum::<usize>()
            + self.nodes.len() * HTML_HANDLE_CHARGE;
    }
    fn ensure_html_capacity(&self, handles: usize, document_bytes: usize) -> Result<usize> {
        if handles > MAX_HTML_HANDLES - self.nodes.len() {
            return Err(PluginError::invalid("HTML 節點句柄預算超限"));
        }
        let charge = document_bytes + handles * HTML_HANDLE_CHARGE;
        if charge > HTML_NATIVE_MEMORY_LIMIT - self.native_bytes {
            return Err(PluginError::invalid("HTML 資源預算超限"));
        }
        Ok(charge)
    }
    fn handles_for_nodes(&mut self, doc: u64, ids: Vec<dom_query::NodeId>) -> Result<Vec<u64>> {
        if ids.len() > MAX_HTML_SELECTION_RESULTS {
            return Err(PluginError::invalid("HTML 查詢結果超過節點上限"));
        }
        // Most selections fit even when every node is new. At the limit, count
        // only distinct unseen nodes so existing handles remain usable.
        if self.ensure_html_capacity(ids.len(), 0).is_err() {
            let unseen: std::collections::HashSet<_> = ids
                .iter()
                .filter(|id| !self.node_handles.contains_key(&(doc, **id)))
                .collect();
            self.ensure_html_capacity(unseen.len(), 0)?;
        }
        Ok(ids
            .into_iter()
            .map(|id| {
                *self.node_handles.entry((doc, id)).or_insert_with(|| {
                    self.next += 1;
                    self.nodes.insert(self.next, (doc, id));
                    self.native_bytes += HTML_HANDLE_CHARGE;
                    self.next
                })
            })
            .collect())
    }
    pub fn sync(&mut self, op: &str, p: Transfer, scope: &str) -> Result<Transfer> {
        let v = p.json();
        let string = |k: &str| {
            v[k].as_str()
                .map(String::from)
                .ok_or_else(|| PluginError::invalid(format!("缺少文本參數 {k}")))
        };
        let bytes = |k: &str| {
            p.field(k)
                .ok_or_else(|| PluginError::invalid(format!("缺少字節參數 {k}")))?
                .bytes()
        };
        let json_result = match op {
            "env" => {
                json!({"platform":if cfg!(target_os="windows"){"windows"}else if cfg!(target_os="macos"){"macos"}else if cfg!(target_os="android"){"android"}else if cfg!(target_os="ios"){"ios"}else{"linux"}})
            }
            "log" => {
                let level = v["level"]
                    .as_str()
                    .filter(|level| matches!(*level, "debug" | "info" | "warn" | "error"))
                    .ok_or_else(|| PluginError::invalid("無效紀錄級別"))?;
                let text = v["text"]
                    .as_str()
                    .ok_or_else(|| PluginError::invalid("缺少紀錄文字"))?;
                self.logs.lock().unwrap().push(level, text, scope, None);
                Value::Null
            }
            "codec.utf8Encode" => return Ok(Transfer::Bytes(string("text")?.into_bytes())),
            "codec.decodeText" => {
                let b = bytes("data")?;
                let label = string("charset")?;
                let enc = encoding_rs::Encoding::for_label(label.as_bytes())
                    .ok_or_else(|| PluginError::invalid("未知字符集"))?;
                json!(enc.decode(&b).0)
            }
            "codec.base64Encode" => {
                let b = bytes("data")?;
                let enc = match (
                    v["urlSafe"].as_bool().unwrap_or(false),
                    v["pad"].as_bool().unwrap_or(true),
                ) {
                    (true, true) => &base64::engine::general_purpose::URL_SAFE,
                    (true, false) => &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                    (false, true) => &base64::engine::general_purpose::STANDARD,
                    (false, false) => &base64::engine::general_purpose::STANDARD_NO_PAD,
                };
                json!(enc.encode(b))
            }
            "codec.base64Decode" => {
                let s = string("text")?
                    .replace(['\n', '\r', ' '], "")
                    .replace('-', "+")
                    .replace('_', "/");
                let config = base64::engine::general_purpose::GeneralPurposeConfig::new()
                    .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent);
                return Ok(Transfer::Bytes(
                    base64::engine::general_purpose::GeneralPurpose::new(
                        &base64::alphabet::STANDARD,
                        config,
                    )
                    .decode(s)
                    .map_err(|_| PluginError::invalid("Base64 格式無效"))?,
                ));
            }
            "codec.hexEncode" => json!(bytes("data")?
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()),
            "codec.hexDecode" => {
                let s = string("text")?;
                if s.len() % 2 != 0 {
                    return Err(PluginError::invalid("十六進制長度無效"));
                }
                return Ok(Transfer::Bytes(
                    s.as_bytes()
                        .chunks(2)
                        .map(|c| {
                            std::str::from_utf8(c)
                                .ok()
                                .and_then(|s| u8::from_str_radix(s, 16).ok())
                                .ok_or_else(|| PluginError::invalid("十六進制格式無效"))
                        })
                        .collect::<Result<Vec<_>>>()?,
                ));
            }
            "crypto.randomUUID" => json!(uuid::Uuid::new_v4().to_string()),
            "crypto.randomBytes" => {
                use rand::RngCore;
                let n = v["length"]
                    .as_u64()
                    .filter(|n| *n <= 65536)
                    .ok_or_else(|| PluginError::invalid("隨機字節長度無效"))?;
                let mut b = vec![0; n as usize];
                rand::rngs::OsRng.fill_bytes(&mut b);
                return Ok(Transfer::Bytes(b));
            }
            "crypto.digest" => {
                let b = bytes("data")?;
                let out = match string("algorithm")?.as_str() {
                    "md5" => md5::Md5::digest(&b).to_vec(),
                    "sha1" => sha1::Sha1::digest(&b).to_vec(),
                    "sha256" => sha2::Sha256::digest(&b).to_vec(),
                    "sha512" => sha2::Sha512::digest(&b).to_vec(),
                    _ => return Err(PluginError::invalid("未知摘要算法")),
                };
                return Ok(Transfer::Bytes(out));
            }
            "crypto.hmac" => {
                use hmac::Mac;
                let key = bytes("key")?;
                let data = bytes("data")?;
                macro_rules! mac {
                    ($t:ty) => {{
                        let mut m = <hmac::Hmac<$t> as Mac>::new_from_slice(&key)
                            .map_err(|_| PluginError::invalid("HMAC key 無效"))?;
                        m.update(&data);
                        m.finalize().into_bytes().to_vec()
                    }};
                }
                return Ok(Transfer::Bytes(match string("algorithm")?.as_str() {
                    "md5" => mac!(md5::Md5),
                    "sha1" => mac!(sha1::Sha1),
                    "sha256" => mac!(sha2::Sha256),
                    "sha512" => mac!(sha2::Sha512),
                    _ => return Err(PluginError::invalid("未知 HMAC 算法")),
                }));
            }
            "crypto.rsaEncrypt" => {
                let padding = string("padding")?;
                if !matches!(padding.as_str(), "pkcs1" | "oaep-sha1" | "oaep-sha256") {
                    return Err(PluginError::invalid("未知 RSA 填充方式"));
                }
                let data = match p.field("data") {
                    Some(Transfer::Bytes(data)) => data,
                    _ => return Err(PluginError::invalid("RSA data 必須是 Uint8Array")),
                };
                let pem = string("publicKey")?;
                // Both decoders validate the modulus (1024–8192 bits) and exponent.
                let key = PublicKey::from_public_key_pem(&pem)
                    .or_else(|_| PublicKey::from_pkcs1_pem(&pem))
                    .map_err(|_| {
                        PluginError::invalid("RSA 公鑰無效：需要 1024–8192 位 SPKI 或 PKCS#1 PEM")
                    })?;
                // The library uses the operating system RNG; OAEP uses an empty label
                // and the selected digest for both OAEP and MGF1.
                let encrypted = match padding.as_str() {
                    "pkcs1" => key.pkcs1v15_encrypt(data),
                    "oaep-sha1" => key.oaep_encrypt::<rsa_sha1::Sha1>(data),
                    "oaep-sha256" => key.oaep_encrypt::<rsa::sha2::Sha256>(data),
                    _ => unreachable!(),
                }
                .map_err(|error| match error {
                    rsa::Error::Rng | rsa::Error::Internal => PluginError::internal("RSA 加密失敗"),
                    _ => PluginError::invalid("RSA 明文過長或參數無效"),
                })?;
                return Ok(Transfer::Bytes(encrypted));
            }
            "crypto.aesEncrypt" | "crypto.aesDecrypt" => {
                return Ok(Transfer::Bytes(aes_transform(
                    &v,
                    bytes("key")?,
                    p.field("iv")
                        .map(Transfer::bytes)
                        .transpose()?
                        .unwrap_or_default(),
                    bytes("data")?,
                    p.field("aad")
                        .map(Transfer::bytes)
                        .transpose()?
                        .unwrap_or_default(),
                    op.ends_with("Encrypt"),
                )?))
            }
            "url.parse" | "url.set" => {
                let mut u = if op == "url.parse" {
                    if let Some(base) = v["base"].as_str() {
                        url::Url::parse(base)
                            .and_then(|b| b.join(v["input"].as_str().unwrap_or("")))
                    } else {
                        url::Url::parse(v["input"].as_str().unwrap_or(""))
                    }
                } else {
                    url::Url::parse(v["url"].as_str().unwrap_or(""))
                }
                .map_err(|_| PluginError::invalid("URL 無效"))?;
                if op == "url.set" {
                    let val = string("value")?;
                    match string("key")?.as_str() {
                        "href" => {
                            u = url::Url::parse(&val)
                                .map_err(|_| PluginError::invalid("URL 無效"))?
                        }
                        "pathname" => u.set_path(&val),
                        "search" => u.set_query(if val.is_empty() {
                            None
                        } else {
                            Some(val.trim_start_matches('?'))
                        }),
                        "hash" => u.set_fragment(if val.is_empty() {
                            None
                        } else {
                            Some(val.trim_start_matches('#'))
                        }),
                        "protocol" => {
                            u.set_scheme(val.trim_end_matches(':'))
                                .map_err(|_| PluginError::invalid("scheme 無效"))?;
                        }
                        "hostname" => u
                            .set_host(Some(&val))
                            .map_err(|_| PluginError::invalid("host 無效"))?,
                        "host" => {
                            let other = url::Url::parse(&format!("{}://{val}", u.scheme()))
                                .map_err(|_| PluginError::invalid("host 無效"))?;
                            u.set_host(other.host_str())
                                .map_err(|_| PluginError::invalid("host 無效"))?;
                            u.set_port(other.port())
                                .map_err(|_| PluginError::invalid("port 無效"))?;
                        }
                        "port" => {
                            u.set_port(if val.is_empty() {
                                None
                            } else {
                                Some(val.parse().map_err(|_| PluginError::invalid("port 無效"))?)
                            })
                            .map_err(|_| PluginError::invalid("port 無效"))?;
                        }
                        "username" => {
                            u.set_username(&val)
                                .map_err(|_| PluginError::invalid("username 無效"))?;
                        }
                        "password" => {
                            u.set_password(Some(&val))
                                .map_err(|_| PluginError::invalid("password 無效"))?;
                        }
                        _ => return Err(PluginError::invalid("URL 屬性無效")),
                    }
                }
                json!({"href":u.as_str(),"origin":u.origin().ascii_serialization(),"protocol":format!("{}:",u.scheme()),"username":u.username(),"password":u.password().unwrap_or(""),"hostname":u.host_str().unwrap_or(""),"host":format!("{}{}",u.host_str().unwrap_or(""),u.port().map(|p|format!(":{p}")).unwrap_or_default()),"port":u.port().map(|p|p.to_string()).unwrap_or_default(),"pathname":u.path(),"search":u.query().map(|s|format!("?{s}")).unwrap_or_default(),"hash":u.fragment().map(|s|format!("#{s}")).unwrap_or_default()})
            }
            "url.queryParse" => {
                let query = v["text"]
                    .as_str()
                    .ok_or_else(|| PluginError::invalid("缺少文本參數 text"))?;
                // The output contains one outer array and three values per key/value pair.
                return query_pairs(query, (MAX_TRANSFER_NODES - 1) / 3);
            }
            "url.queryEncode" => {
                let mut s = url::form_urlencoded::Serializer::new(String::new());
                for pair in v["pairs"]
                    .as_array()
                    .ok_or_else(|| PluginError::invalid("查詢參數無效"))?
                {
                    s.append_pair(
                        pair[0].as_str().unwrap_or(""),
                        pair[1].as_str().unwrap_or(""),
                    );
                }
                json!(s.finish())
            }
            "guo.parseHtmlTree" => {
                if scope.is_empty() {
                    return Err(PluginError::new("UNSUPPORTED", "HTML 解析需要活動調用"));
                }
                let html = string("text")?;
                self.ensure_html_capacity(0, HTML_DOCUMENT_BASE_CHARGE + html.len())?;
                return Ok(Transfer::String(guo::html_rows(&html)?));
            }
            "guo.gzip" | "guo.gunzip" => {
                if scope.is_empty() {
                    return Err(PluginError::new("UNSUPPORTED", "壓縮操作需要活動調用"));
                }
                return Ok(Transfer::Bytes(guo::gzip(bytes("data")?, op == "guo.gzip")?));
            }
            "html.parse" => {
                if scope.is_empty() {
                    return Err(PluginError::new("UNSUPPORTED", "HTML 解析需要活動調用"));
                }
                let html = string("html")?;
                if html.len() > 8 * 1024 * 1024 || self.docs.len() >= MAX_HTML_DOCUMENTS {
                    return Err(PluginError::invalid("HTML 資源預算超限"));
                }
                let document_charge = HTML_DOCUMENT_BASE_CHARGE
                    .checked_add(html.len())
                    .ok_or_else(|| PluginError::invalid("HTML 資源預算超限"))?;
                let charge = self.ensure_html_capacity(1, document_charge)?;
                self.next += 1;
                let doc = self.next;
                let d = dom_query::Document::from(html);
                let root = d.root().id;
                self.docs.insert(doc, (scope.into(), d, document_charge));
                self.next += 1;
                let handle = self.next;
                self.nodes.insert(handle, (doc, root));
                self.node_handles.insert((doc, root), handle);
                self.native_bytes += charge;
                json!(handle)
            }
            "html.node" => {
                let handle = v["handle"]
                    .as_u64()
                    .ok_or_else(|| PluginError::invalid("節點句柄無效"))?;
                let (doc, node) = *self
                    .nodes
                    .get(&handle)
                    .ok_or_else(|| PluginError::invalid("節點句柄已失效"))?;
                let (owner, d, _) = self
                    .docs
                    .get(&doc)
                    .ok_or_else(|| PluginError::invalid("文檔已失效"))?;
                if owner != scope {
                    return Err(PluginError::invalid("節點不得跨調用使用"));
                }
                let node = dom_query::NodeRef::new(node, &d.tree);
                let mut selected = None;
                let result = match string("op")?.as_str() {
                    "tag" => json!(node
                        .node_name()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "#document".into())),
                    "text" => json!(node.text().split_whitespace().collect::<Vec<_>>().join(" ")),
                    "ownText" => json!(node
                        .immediate_text()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")),
                    "attr" => json!(node.attr(&string("name")?).map(|s| s.to_string())),
                    "attrs" => json!(node
                        .attrs()
                        .iter()
                        .map(|a| (a.name.local.to_string(), a.value.to_string()))
                        .collect::<BTreeMap<_, _>>()),
                    "html" => json!(node.inner_html().to_string()),
                    "outerHtml" => json!(node.html().to_string()),
                    "select" => {
                        let sel = string("selector")?;
                        let matcher = dom_query::Matcher::new(&sel)
                            .map_err(|_| PluginError::invalid("CSS 選擇器無效"))?;
                        selected = Some(
                            dom_query::Selection::from(node)
                                .select_matcher_iter(&matcher)
                                .take(MAX_HTML_SELECTION_RESULTS + 1)
                                .map(|n| n.id)
                                .collect::<Vec<_>>(),
                        );
                        Value::Null
                    }
                    "children" => {
                        selected = Some(
                            node.children_it(false)
                                .filter(|child| child.is_element())
                                .take(MAX_HTML_SELECTION_RESULTS + 1)
                                .map(|n| n.id)
                                .collect(),
                        );
                        Value::Null
                    }
                    "parent" => {
                        selected = Some(node.parent().map(|n| vec![n.id]).unwrap_or_default());
                        Value::Null
                    }
                    _ => return Err(PluginError::invalid("節點操作無效")),
                };
                if let Some(ids) = selected {
                    let handles = self.handles_for_nodes(doc, ids)?;
                    if v["op"] == "parent" {
                        json!(handles.first())
                    } else {
                        json!(handles)
                    }
                } else {
                    result
                }
            }
            _ => {
                return Err(PluginError::new(
                    "UNSUPPORTED",
                    format!("宿主尚未實現 {op}"),
                ))
            }
        };
        Ok(Transfer::from_json(json_result))
    }
}
fn query_pairs(query: &str, max_pairs: usize) -> Result<Transfer> {
    let mut pairs = Vec::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if pairs.len() == max_pairs {
            return Err(PluginError::invalid("URL 查詢參數數量超限"));
        }
        pairs.push(Transfer::Array(vec![
            Transfer::String(key.into_owned()),
            Transfer::String(value.into_owned()),
        ]));
    }
    Ok(Transfer::Array(pairs))
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn bounded_query_keeps_duplicate_names_order_and_decoding() {
        let input = "label=A+B&label=%E5%A5%BD";
        assert_eq!(
            query_pairs(input, 2).unwrap().json(),
            json!([["label", "A B"], ["label", "好"]])
        );
        assert_eq!(query_pairs(input, 1).unwrap_err().code, "INVALID_ARGUMENT");
    }
}

pub(crate) fn aes_transform(
    v: &Value,
    key: Vec<u8>,
    iv: Vec<u8>,
    mut data: Vec<u8>,
    aad: Vec<u8>,
    encrypt: bool,
) -> Result<Vec<u8>> {
    let mode = v["mode"]
        .as_str()
        .ok_or_else(|| PluginError::invalid("AES 缺少 mode"))?;
    let error = || PluginError::invalid("AES 參數、填充或認證標籤無效");
    if !matches!(key.len(), 16 | 24 | 32) {
        return Err(error());
    }
    if mode == "gcm" {
        use aes_gcm::aead::{Aead, Payload};
        if iv.len() != 12 {
            return Err(error());
        }
        macro_rules! gcm {
            ($t:ty) => {{
                let c = <$t>::new_from_slice(&key).map_err(|_| error())?;
                let n = aes_gcm::Nonce::from_slice(&iv);
                let p = Payload {
                    msg: &data,
                    aad: &aad,
                };
                if encrypt {
                    c.encrypt(n, p)
                } else {
                    c.decrypt(n, p)
                }
                .map_err(|_| error())
            }};
        }
        return match key.len() {
            16 => gcm!(aes_gcm::Aes128Gcm),
            24 => gcm!(aes_gcm::AesGcm<aes::Aes192,aes_gcm::aead::consts::U12>),
            32 => gcm!(aes_gcm::Aes256Gcm),
            _ => Err(error()),
        };
    }
    if mode == "ctr" {
        if iv.len() != 16 {
            return Err(error());
        }
        macro_rules! ctr {
            ($t:ty) => {{
                let mut c = ctr::Ctr128BE::<$t>::new_from_slices(&key, &iv).map_err(|_| error())?;
                c.apply_keystream(&mut data);
            }};
        }
        match key.len() {
            16 => ctr!(aes::Aes128),
            24 => ctr!(aes::Aes192),
            32 => ctr!(aes::Aes256),
            _ => return Err(error()),
        };
        return Ok(data);
    }
    if !matches!(mode, "cbc" | "ecb") || mode == "cbc" && iv.len() != 16 {
        return Err(error());
    }
    let padding = v["padding"].as_str().unwrap_or("pkcs7");
    if !matches!(padding, "pkcs7" | "none") {
        return Err(error());
    }
    if encrypt && padding == "pkcs7" {
        let n = 16 - data.len() % 16;
        data.extend(std::iter::repeat_n(n as u8, n));
    }
    if data.len() % 16 != 0 {
        return Err(error());
    }
    let mut previous = if mode == "cbc" { iv } else { vec![0; 16] };
    macro_rules! blocks {
        ($t:ty) => {{
            let cipher = <$t>::new_from_slice(&key).map_err(|_| error())?;
            for block in data.chunks_mut(16) {
                let original = block.to_vec();
                if encrypt && mode == "cbc" {
                    for (i, b) in block.iter_mut().enumerate() {
                        *b ^= previous[i];
                    }
                }
                if encrypt {
                    cipher.encrypt_block(block.into());
                } else {
                    cipher.decrypt_block(block.into());
                }
                if !encrypt && mode == "cbc" {
                    for (i, b) in block.iter_mut().enumerate() {
                        *b ^= previous[i];
                    }
                }
                if mode == "cbc" {
                    previous = if encrypt { block.to_vec() } else { original };
                }
            }
        }};
    }
    match key.len() {
        16 => blocks!(aes::Aes128),
        24 => blocks!(aes::Aes192),
        32 => blocks!(aes::Aes256),
        _ => return Err(error()),
    };
    if !encrypt && padding == "pkcs7" {
        let n = *data.last().ok_or_else(error)? as usize;
        if n == 0
            || n > 16
            || data.len() < n
            || !data[data.len() - n..].iter().all(|b| *b as usize == n)
        {
            return Err(error());
        }
        data.truncate(data.len() - n);
    }
    Ok(data)
}
use std::collections::BTreeMap;

#[cfg(test)]
mod html_resource_tests {
    use super::*;

    fn call(native: &mut Native, op: &str, value: Value) -> Result<Value> {
        native
            .sync(op, Transfer::from_json(value), "call")
            .map(|value| value.json())
    }

    fn parse(native: &mut Native, html: String) -> Result<u64> {
        Ok(call(native, "html.parse", json!({"html": html}))?
            .as_u64()
            .unwrap())
    }

    #[test]
    #[ignore = "timing benchmark; run single-threaded in release mode with --nocapture"]
    fn benchmark_html_selection() {
        use std::time::Instant;
        for size in [24, 600, 1440, MAX_HTML_SELECTION_RESULTS] {
            let html = format!(
                "<ul>{}</ul>",
                "<li><a href='/episode'>Play</a></li>".repeat(size)
            );
            let mut first = Vec::new();
            let mut repeat = Vec::new();
            for _ in 0..9 {
                let mut native = Native::new(Default::default());
                let root = parse(&mut native, html.clone()).unwrap();
                let query = json!({"handle":root, "op":"select", "selector":"li a"});
                let start = Instant::now();
                let result = call(&mut native, "html.node", query.clone()).unwrap();
                first.push(start.elapsed().as_nanos());
                assert_eq!(result.as_array().unwrap().len(), size);
                let start = Instant::now();
                let again = call(&mut native, "html.node", query).unwrap();
                repeat.push(start.elapsed().as_nanos());
                assert_eq!(again, result);
            }
            first.sort_unstable();
            repeat.sort_unstable();
            println!(
                "{size} links: first={} ns, repeated={} ns (medians)",
                first[4], repeat[4]
            );
        }
    }

    #[test]
    fn repeated_selection_reuses_native_handle() {
        let mut native = Native::new(Default::default());
        let root = parse(&mut native, "<main><span>safe</span></main>".into()).unwrap();
        let params = json!({"handle": root, "op": "select", "selector": "span"});
        let first = call(&mut native, "html.node", params.clone()).unwrap();

        for _ in 0..1000 {
            assert_eq!(call(&mut native, "html.node", params.clone()).unwrap(), first);
        }

        assert_eq!(native.nodes.len(), 2);
        assert_eq!(
            call(
                &mut native,
                "html.node",
                json!({"handle": root, "op": "text"}),
            )
            .unwrap(),
            json!("safe")
        );
    }

    #[test]
    fn oversized_selection_is_rejected_before_handles_are_added() {
        let mut native = Native::new(Default::default());
        let html = format!("<main>{}</main>", "<i></i>".repeat(MAX_HTML_SELECTION_RESULTS + 1));
        let root = parse(&mut native, html).unwrap();

        let error = call(
            &mut native,
            "html.node",
            json!({"handle": root, "op": "select", "selector": "i"}),
        )
        .unwrap_err();

        assert_eq!(error.code, "INVALID_ARGUMENT");
        assert_eq!(native.nodes.len(), 1);
    }

    #[test]
    fn movie_catalog_fits_and_uses_the_shared_budget_until_cleanup() {
        let mut html = String::from("<html><body><ul>");
        for i in 0..600 {
            html.push_str(&format!(
                concat!(
                    r#"<li class="movie-card" data-id="{0}"><article class="summary">"#,
                    r#"<a class="poster" href="/movies/{0}">"#,
                    r#"<img alt="Poster {0}" loading="lazy" src="/posters/{0}.jpg"></a>"#,
                    r#"<header><h2><a href="/movies/{0}">Movie {0}</a></h2></header>"#,
                    r#"<p class="metadata"><span class="year">2025</span>"#,
                    r#"<span class="genre">Comedy</span></p></article></li>"#
                ),
                i
            ));
        }
        html.push_str("</ul></body></html>");
        let mut native = Native::new(Default::default());
        let root = parse(&mut native, html.clone()).unwrap();
        let nodes = call(
            &mut native,
            "html.node",
            json!({"handle": root, "op": "select", "selector": "article h2 a"}),
        )
        .unwrap();
        assert_eq!(nodes.as_array().unwrap().len(), 600);
        let last = call(
            &mut native,
            "html.node",
            json!({"handle": nodes[599], "op": "text"}),
        )
        .unwrap();
        assert_eq!(last, "Movie 599");
        let doc_charge = HTML_DOCUMENT_BASE_CHARGE + html.len() + HTML_HANDLE_CHARGE;
        assert_eq!(native.native_bytes, doc_charge + 600 * HTML_HANDLE_CHARGE);
        let other_root = native
            .sync(
                "html.parse",
                Transfer::from_json(json!({"html": html})),
                "overlap",
            )
            .unwrap()
            .json();
        let select = json!({"handle": other_root, "op":"select", "selector":"article h2 a"});
        assert!(call(&mut native, "html.node", select.clone()).is_err());
        let handles = native
            .sync("html.node", Transfer::from_json(select.clone()), "overlap")
            .unwrap()
            .json();
        assert_ne!(handles, nodes);
        native.clear("call");
        assert_eq!(native.native_bytes, doc_charge + 600 * HTML_HANDLE_CHARGE);
        assert_eq!(
            native
                .sync("html.node", Transfer::from_json(select), "overlap")
                .unwrap()
                .json(),
            handles
        );
        native.clear("overlap");
        assert_eq!(native.native_bytes, 0);
        parse(&mut native, html).unwrap();
    }

    #[test]
    fn quota_checks_include_roots_and_keep_both_indexes_atomic() {
        let mut native = Native::new(Default::default());
        let group = "<a href='/episode'>Play</a>";
        let html = [("a", 4096), ("b", 4096), ("c", 4096), ("d", 4095), ("e", 1)]
            .map(|(class, count)| {
                format!("<section class='{class}'>{}</section>", group.repeat(count))
            })
            .join("");
        let root = parse(&mut native, html).unwrap();
        let select = |n: &mut Native, selector: &str| {
            call(
                n,
                "html.node",
                json!({
                    "handle": root, "op": "select", "selector": selector,
                }),
            )
        };
        for selector in [".a a", ".b a", ".c a", ".d a"] {
            select(&mut native, selector).unwrap();
        }
        assert_eq!(native.nodes.len(), MAX_HTML_HANDLES);
        let bytes = native.native_bytes;
        let next = native.next;
        assert!(parse(&mut native, "<p>x</p>".into()).is_err());
        assert!(select(&mut native, ".e a").is_err());
        assert_eq!(
            select(&mut native, ".b a")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            4096
        );
        assert_eq!(native.node_handles.len(), MAX_HTML_HANDLES);
        assert_eq!(native.native_bytes, bytes);
        assert_eq!(native.next, next);
        native.clear("call");
        assert!(native.node_handles.is_empty());
        assert!(parse(&mut native, "<p>x</p>".into()).is_ok());
    }

    #[test]
    fn native_budget_rejects_before_document_insertion_and_clear_reclaims_charge() {
        let mut native = Native::new(Default::default());
        let root = parse(&mut native, "<p>safe</p>".into()).unwrap();
        assert!(native.native_bytes > 0);
        native.clear("call");
        assert_eq!(native.native_bytes, 0);
        assert!(native.docs.is_empty());
        assert!(native.nodes.is_empty());
        assert_eq!(
            call(
                &mut native,
                "html.node",
                json!({"handle": root, "op": "text"}),
            )
            .unwrap_err()
            .code,
            "INVALID_ARGUMENT"
        );

        native.native_bytes = HTML_NATIVE_MEMORY_LIMIT;
        let error = parse(&mut native, "<p>blocked</p>".into()).unwrap_err();
        assert_eq!(error.code, "INVALID_ARGUMENT");
        assert!(native.docs.is_empty());
        assert!(native.nodes.is_empty());
    }
}
