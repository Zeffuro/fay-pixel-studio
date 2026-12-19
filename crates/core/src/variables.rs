use crate::Label;
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, sync::Arc};

type Format = Box<dyn Fn(&str) -> String>;
type Read = Arc<dyn Fn() -> Option<(Vec<String>, Option<Format>)> + Send + Sync>;

struct Provider {
    fields: Vec<(Label, Label)>,
    read: Read,
    format_key: Option<Label>,
}

#[derive(Default)]
pub struct Variables(BTreeMap<Label, Provider>);

impl Variables {
    /// Read one in-memory snapshot for all fields in a namespace. Do I/O in the plugin, outside the renderer.
    pub fn register<const N: usize>(
        &mut self,
        namespace: Label,
        fields: [(Label, Label); N],
        read: impl Fn() -> Option<[String; N]> + Send + Sync + 'static,
    ) -> Result<()> {
        self.add(
            namespace,
            fields.to_vec(),
            None,
            Arc::new(move || Some((read()?.into(), None))),
        )
    }

    /// The formatter for `{namespace.key:pattern}` shares the sampled values' timestamp.
    pub fn register_formatted<const N: usize, F: Fn(&str) -> String + 'static>(
        &mut self,
        namespace: Label,
        fields: [(Label, Label); N],
        key: Label,
        read: impl Fn() -> Option<([String; N], F)> + Send + Sync + 'static,
    ) -> Result<()> {
        ensure!(
            fields.iter().any(|&(name, _)| name == key),
            "Unknown format field: {key}"
        );
        self.add(
            namespace,
            fields.to_vec(),
            Some(key),
            Arc::new(move || {
                let (values, format) = read()?;
                Some((values.into(), Some(Box::new(format))))
            }),
        )
    }

    fn add(
        &mut self,
        namespace: Label,
        fields: Vec<(Label, Label)>,
        format_key: Option<Label>,
        read: Read,
    ) -> Result<()> {
        let valid = |key: &str| {
            !key.is_empty()
                && key
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        };
        ensure!(
            valid(namespace) && !self.0.contains_key(namespace),
            "Invalid or duplicate namespace: {namespace}"
        );
        for (i, (key, _)) in fields.iter().enumerate() {
            ensure!(
                valid(key) && fields[..i].iter().all(|(other, _)| other != key),
                "Invalid or duplicate field: {key}"
            );
        }
        self.0.insert(
            namespace,
            Provider {
                fields,
                read,
                format_key,
            },
        );
        Ok(())
    }

    pub fn fields(&self) -> impl Iterator<Item = (Label, Label, Label)> + '_ {
        self.0.iter().flat_map(|(&ns, provider)| {
            provider
                .fields
                .iter()
                .map(move |&(key, label)| (ns, key, label))
        })
    }

    pub fn compile(&self, template: &str) -> Template {
        let mut providers = BTreeMap::new();
        let mut readers = Vec::new();
        let mut parts = Vec::new();
        let mut rest = template;
        while let Some((before, after)) = rest.split_once('{') {
            parts.push(Part::Text(before.to_owned()));
            if let Some(after) = after.strip_prefix('{') {
                parts.push(Part::Text("{".into()));
                rest = after;
                continue;
            }
            let Some((name, tail)) = after.split_once('}') else {
                parts.push(Part::Text("{".into()));
                rest = after;
                break;
            };
            let (field, pattern) = name
                .split_once(':')
                .map_or((name, None), |(field, p)| (field, Some(p)));
            if let Some((namespace, key)) = field.split_once('.')
                && let Some(provider) = self.0.get(namespace)
                && (pattern.is_none() || provider.format_key == Some(key))
                && let Some(index) = provider.fields.iter().position(|&(field, _)| field == key)
            {
                let reader = *providers.entry(namespace).or_insert_with(|| {
                    readers.push(provider.read.clone());
                    readers.len() - 1
                });
                parts.push(Part::Field(reader, index, pattern.map(str::to_owned)));
            } else {
                parts.push(Part::Text(format!("{{{name}}}")));
            }
            rest = tail;
        }
        parts.push(Part::Text(rest.to_owned()));
        Template { readers, parts }
    }
}

enum Part {
    Text(String),
    Field(usize, usize, Option<String>),
}

pub struct Template {
    readers: Vec<Read>,
    parts: Vec<Part>,
}

impl Template {
    pub fn render(&self, limit: usize) -> String {
        let snapshots: Vec<_> = self.readers.iter().map(|read| read()).collect();
        let mut result = String::new();
        let mut left = limit;
        for part in &self.parts {
            let formatted;
            let text = match part {
                Part::Text(text) => text.as_str(),
                Part::Field(provider, field, pattern) => match (&snapshots[*provider], pattern) {
                    (Some((_, Some(format))), Some(pattern)) => {
                        formatted = format(pattern);
                        &formatted
                    }
                    (Some((values, _)), _) => &values[*field],
                    (None, _) => "-",
                },
            };
            for ch in text.chars() {
                if left == 0 {
                    return result;
                }
                result.push(ch);
                left -= 1;
            }
        }
        result
    }
}

#[test]
fn formatted_fields_share_one_snapshot_and_only_parse_opted_in_keys() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut vars = Variables::default();
    let count = AtomicUsize::new(0);
    vars.register_formatted(
        "data",
        [("value", "value"), ("format", "format")],
        "format",
        move || {
            let n = count.fetch_add(1, Ordering::Relaxed);
            Some((
                [n.to_string(), "default".to_owned()],
                move |pattern: &str| format!("{n}-{pattern}"),
            ))
        },
    )?;
    let template = vars
        .compile("{data.value} {data.format:a:b} {data.format} {data.value:x} {{data.format:z}");
    assert_eq!(
        template.render(100),
        "0 0-a:b default {data.value:x} {data.format:z}"
    );
    assert_eq!(template.render(5), "1 1-a");
    Ok(())
}

#[test]
fn providers_are_sampled_once_and_values_are_never_evaluated_as_templates() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut vars = Variables::default();
    let count = AtomicUsize::new(0);
    vars.register("test", [("score", "score"), ("name", "name")], move || {
        Some([
            count.fetch_add(1, Ordering::Relaxed).to_string(),
            "{test.score}".into(),
        ])
    })
    .unwrap();
    assert!(
        vars.register("test", [("value", "value")], || None)
            .is_err()
    );
    assert!(
        vars.register("bad", [("x", "x"), ("x", "y")], || None)
            .is_err()
    );
    vars.register("off", [("value", "value")], || None).unwrap();
    let text = vars.compile("{test.score}/{test.score} {test.name} {off.value} {other.value}");
    assert_eq!(text.render(80), "0/0 {test.score} - {other.value}");
    assert_eq!(text.render(3), "1/1");
    assert_eq!(vars.compile("🎄{{test.name}").render(7), "🎄{test.");
}
