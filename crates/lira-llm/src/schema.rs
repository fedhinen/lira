//! JSON Schema único de `MeetingSummary` para OpenAI (strict), Anthropic y Bedrock:
//! `additionalProperties: false` y todo en `required` en cada objeto, opcionales como
//! `["string","null"]`, y sin `$ref`, `oneOf`, `format` ni restricciones de longitud o rango.
use serde_json::{Value, json};

pub fn summary_schema() -> Value {
    let cited = |extra: Option<(&str, Value)>| {
        let mut props = serde_json::Map::new();
        props.insert("text".into(), json!({ "type": "string" }));
        if let Some((k, v)) = extra {
            props.insert(k.into(), v);
        }
        props.insert(
            "citations".into(),
            json!({
                "type": "array",
                "items": { "type": "integer" },
                "description": "Ids of the transcript segments that support this item (the N in [SN])."
            }),
        );
        let required: Vec<&String> = props.keys().collect();
        json!({
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        })
    };
    let owner = (
        "owner",
        json!({
            "type": ["string", "null"],
            "description": "Person responsible, only if the transcript makes it clear; otherwise null."
        }),
    );
    json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "summary": { "type": "string" },
            "key_points": { "type": "array", "items": cited(None) },
            "action_items": { "type": "array", "items": cited(Some(owner)) },
            "decisions": { "type": "array", "items": cited(None) }
        },
        "required": ["title", "summary", "key_points", "action_items", "decisions"],
        "additionalProperties": false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActionItem, Decision, KeyPoint, MeetingSummary};
    use std::collections::BTreeSet;

    const FORBIDDEN: &[&str] = &[
        "$ref",
        "$defs",
        "definitions",
        "oneOf",
        "not",
        "format",
        "minLength",
        "maxLength",
        "minimum",
        "maximum",
        "multipleOf",
        "maxItems",
        "nullable",
        "patternProperties",
    ];

    /// Reglas comunes a los tres proveedores; devuelve cuántas propiedades usan uniones.
    fn check(v: &Value, path: &str) -> usize {
        let obj = v.as_object().expect(path);
        for k in FORBIDDEN {
            assert!(!obj.contains_key(*k), "{path}: `{k}` no admitido");
        }
        if let Some(min) = obj.get("minItems") {
            assert!(min.as_u64().unwrap() <= 1, "{path}: minItems > 1");
        }
        let mut unions =
            usize::from(obj.get("type").is_some_and(Value::is_array) || obj.contains_key("anyOf"));
        if obj.get("type") == Some(&json!("object")) {
            assert_eq!(
                obj.get("additionalProperties"),
                Some(&json!(false)),
                "{path}"
            );
            let props: BTreeSet<&str> = obj["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let req: BTreeSet<&str> = obj["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap())
                .collect();
            assert_eq!(
                props, req,
                "{path}: todas las propiedades deben ser required"
            );
            for (k, p) in obj["properties"].as_object().unwrap() {
                unions += check(p, &format!("{path}.{k}"));
            }
        }
        if let Some(items) = obj.get("items") {
            unions += check(items, &format!("{path}[]"));
        }
        unions
    }

    /// Claves de objetos en profundidad, siguiendo el primer elemento de cada array.
    fn keys(v: &Value, path: &str, out: &mut BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    let p = format!("{path}.{k}");
                    out.insert(p.clone());
                    keys(x, &p, out);
                }
            }
            Value::Array(a) => a
                .iter()
                .take(1)
                .for_each(|x| keys(x, &format!("{path}[]"), out)),
            _ => {}
        }
    }

    fn schema_keys(v: &Value, path: &str, out: &mut BTreeSet<String>) {
        if let Some(props) = v.get("properties").and_then(Value::as_object) {
            for (k, p) in props {
                let p2 = format!("{path}.{k}");
                out.insert(p2.clone());
                schema_keys(p, &p2, out);
            }
        }
        if let Some(items) = v.get("items") {
            schema_keys(items, &format!("{path}[]"), out);
        }
    }

    #[test]
    fn schema_cumple_reglas_comunes() {
        let unions = check(&summary_schema(), "$");
        assert!(unions <= 16, "Anthropic y Bedrock admiten ≤16 uniones");
    }

    #[test]
    fn schema_coincide_con_tipos() {
        let sample = MeetingSummary {
            title: "t".into(),
            summary: "s".into(),
            key_points: vec![KeyPoint {
                text: "k".into(),
                citations: vec![1],
            }],
            action_items: vec![ActionItem {
                text: "a".into(),
                owner: None,
                citations: vec![2],
            }],
            decisions: vec![Decision {
                text: "d".into(),
                citations: vec![3],
            }],
        };
        let (mut a, mut b) = (BTreeSet::new(), BTreeSet::new());
        keys(&serde_json::to_value(&sample).unwrap(), "$", &mut a);
        schema_keys(&summary_schema(), "$", &mut b);
        assert_eq!(a, b);
    }
}
