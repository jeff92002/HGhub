// Bound conversions while the value is still owned by the isolated JS runtime.
use crate::{
    wire::{Transfer, MAX_TRANSFER_NODES},
    PluginError, Result,
};
use rquickjs::{Atom, TypedArray};
use rquickjs::{Object, Value as JsValue};
use std::collections::BTreeMap;

const RESULT_BYTES: usize = 8 * 1024 * 1024;
const ERROR_BYTES: usize = 16 * 1024;

struct Budget {
    bytes: usize,
    nodes: usize,
}
fn too_large() -> PluginError {
    PluginError::invalid("可傳遞資料超過大小上限")
}
fn invalid() -> PluginError {
    PluginError::internal("插件返回了不可傳遞的資料")
}

impl Budget {
    fn charge(&mut self, n: usize) -> Result<()> {
        self.bytes = self.bytes.checked_sub(n).ok_or_else(too_large)?;
        Ok(())
    }

    fn string(&mut self, value: rquickjs::String<'_>) -> Result<String> {
        let view = value.clone().to_cstring().map_err(|_| invalid())?;
        self.charge(view.len() + 2)?;
        let text = value.to_string().map_err(|_| invalid())?;
        let extra = text
            .bytes()
            .map(|b| match b {
                b'"' | b'\\' | 8 | 9 | 10 | 12 | 13 => 1,
                0..=31 => 5,
                _ => 0,
            })
            .sum();
        self.charge(extra)?;
        Ok(text)
    }

    fn read<'js>(
        &mut self,
        value: JsValue<'js>,
        plain: &Object<'js>,
        depth: usize,
    ) -> Result<Transfer> {
        if depth > 32 {
            return Err(PluginError::invalid("資料嵌套超過 32 層"));
        }
        self.nodes = self.nodes.checked_sub(1).ok_or_else(too_large)?;
        if value.is_null() || value.is_undefined() {
            self.charge(4)?;
            return Ok(Transfer::Null);
        }
        if let Some(b) = value.as_bool() {
            self.charge(if b { 4 } else { 5 })?;
            return Ok(Transfer::Bool(b));
        }
        if let Some(n) = value.as_number() {
            if !n.is_finite() {
                return Err(invalid());
            }
            let number = Transfer::Number(n);
            self.charge(number.json().to_string().len())?;
            return Ok(number);
        }
        if let Some(s) = value.as_string() {
            return Ok(Transfer::String(self.string(s.clone())?));
        }
        let obj = value.as_object().ok_or_else(invalid)?;
        if value.is_proxy() {
            return Err(invalid());
        }
        if obj.is_typed_array::<u8>() {
            let array = TypedArray::<u8>::from_object(obj.clone()).map_err(|_| invalid())?;
            let bytes = array.as_bytes().ok_or_else(invalid)?;
            self.charge(4 + bytes.len())?;
            return Ok(Transfer::Bytes(bytes.to_vec()));
        }
        self.charge(2)?;
        if let Some(array) = value.as_array() {
            let len: u32 = obj.get("length").map_err(|_| invalid())?;
            let len = len as usize;
            if len > self.nodes {
                return Err(too_large());
            }
            self.charge(len.saturating_sub(1))?;
            let mut items = Vec::new();
            for i in 0..len {
                let child: JsValue = array.get(i).map_err(|_| invalid())?;
                if child.is_undefined() {
                    return Err(invalid());
                }
                items.push(self.read(child, plain, depth + 1)?);
            }
            return Ok(Transfer::Array(items));
        }
        if value.is_function() || obj.get_prototype().as_ref().is_some_and(|p| p != plain) {
            return Err(invalid());
        }
        let mut items = BTreeMap::new();
        let props = obj.props::<Atom, JsValue>();
        if props.len() > self.nodes {
            return Err(too_large());
        }
        for prop in props {
            let (key, child) = prop.map_err(|_| invalid())?;
            if child.is_undefined() {
                self.nodes = self.nodes.checked_sub(1).ok_or_else(too_large)?;
                continue;
            }
            self.charge(if items.is_empty() { 1 } else { 2 })?;
            let key = self.string(key.to_js_string().map_err(|_| invalid())?)?;
            items.insert(key, self.read(child, plain, depth + 1)?);
        }
        Ok(Transfer::Object(items))
    }
}

fn read(raw: JsValue<'_>, bytes: usize, nodes: usize) -> Result<(Transfer, usize)> {
    let plain = Object::new(raw.ctx().clone())
        .map_err(|_| invalid())?
        .get_prototype()
        .ok_or_else(invalid)?;
    let mut budget = Budget { bytes, nodes };
    let value = budget.read(raw, &plain, 0)?;
    // Sparse JSON values still occupy native slots in a retained operation.
    let retained = bytes - budget.bytes + (nodes - budget.nodes) * std::mem::size_of::<Transfer>();
    Ok((value, retained))
}

pub(super) fn arguments(raw: JsValue<'_>) -> Result<(Transfer, usize)> {
    read(raw, RESULT_BYTES, MAX_TRANSFER_NODES).map_err(|error| {
        if error.code == "INTERNAL" {
            PluginError::invalid("宿主橋接參數無效")
        } else {
            error
        }
    })
}

pub(super) fn decode(ok: bool, raw: JsValue<'_>) -> Result<Transfer> {
    if ok {
        return read(raw, RESULT_BYTES, MAX_TRANSFER_NODES).map(|(value, _)| value);
    }
    let (value, _) = read(raw, ERROR_BYTES, 2048)?;
    let mut error: PluginError = serde_json::from_value(value.json())
        .unwrap_or_else(|_| PluginError::internal("插件執行失敗"));
    error.plugin_id = None;
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rquickjs::{Context, Runtime};

    #[test]
    fn counts_escaped_text_keys_and_nested_binary_before_copying() {
        let rt = Runtime::new().unwrap();
        let ctx = Context::full(&rt).unwrap();
        ctx.with(|ctx| {
            let raw: JsValue = ctx
                .eval("({s:'a\\n', b:new Uint8Array([2,3]), missing:undefined})")
                .unwrap();
            let plain = Object::new(ctx.clone()).unwrap().get_prototype().unwrap();
            let size = r#"{"s":"a\n","b":null}"#.len() + 2;
            let mut exact = Budget {
                bytes: size,
                nodes: 4,
            };
            let decoded = exact.read(raw.clone(), &plain, 0).unwrap();
            assert_eq!(decoded.field("b").unwrap().bytes().unwrap(), [2, 3]);
            assert_eq!(exact.bytes, 0);
            assert!(Budget {
                bytes: size - 1,
                nodes: 4
            }
            .read(raw.clone(), &plain, 0)
            .is_err());
            assert!(Budget {
                bytes: size,
                nodes: 3
            }
            .read(raw, &plain, 0)
            .is_err());
        });
    }
}
