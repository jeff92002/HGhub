//! User rules are shared by all plugin instances, including distribution downloads.
use crate::{
    store::{atomic_write, now},
    PluginError, Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Mutex,
};
use url::Host;

const MAX_DOMAIN_ENTRIES: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DomainRules {
    pub whitelist_only: bool,
    pub blacklist: BTreeSet<String>,
    pub whitelist: BTreeSet<String>,
}

pub(crate) fn normalize(input: &str) -> Result<String> {
    let invalid = || {
        PluginError::invalid(format!(
            "請輸入單一域名或 IP（不含網址、連接埠或萬用字元）：{input}"
        ))
    };
    let host = input.trim().trim_end_matches('.');
    if host.is_empty() || host.len() > 253 || host.contains(['/', '@', '?', '#', '*', '%', '\\']) {
        return Err(invalid());
    }
    let parsed = Host::parse(host).map_err(|_| invalid())?;
    if let Host::Domain(name) = &parsed {
        if name.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }) {
            return Err(invalid());
        }
    }
    Ok(parsed.to_string())
}

impl DomainRules {
    fn validated(mut self) -> Result<Self> {
        for entries in [&mut self.blacklist, &mut self.whitelist] {
            if entries.len() > 2048 {
                return Err(PluginError::invalid("每份名單最多可設 2048 個域名"));
            }
            *entries = entries
                .iter()
                .map(|s| normalize(s))
                .collect::<Result<_>>()?;
        }
        Ok(self)
    }
    fn denial(&self, host: &str) -> Option<&'static str> {
        let matches = |rules: &BTreeSet<String>| {
            if rules.contains(host) {
                return true;
            }
            if host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[') {
                return false;
            }
            host.match_indices('.')
                .any(|(pos, _)| rules.contains(&host[pos + 1..]))
        };
        if matches(&self.blacklist) {
            Some("黑名單")
        } else if self.whitelist_only && !matches(&self.whitelist) {
            Some("不在白名單")
        } else {
            None
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    at: u64,
    plugin_id: String,
    plugin_name: String,
    domain: String,
    purpose: &'static str,
    reason: Option<&'static str>,
}

#[derive(Default, Serialize)]
struct Counts {
    attempts: u64,
    blocked: u64,
}

#[derive(Default)]
struct State {
    rules: DomainRules,
    generation: u64,
    domains: BTreeMap<(String, String), (String, Counts)>,
    domain_order: VecDeque<(String, String)>,
    recent: VecDeque<Event>,
    blocked: VecDeque<Event>,
}

#[derive(Default)]
pub struct DomainGuard {
    state: Mutex<State>,
    path: Option<PathBuf>,
}

impl DomainGuard {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let rules = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<DomainRules>(&bytes)
                .map_err(|_| PluginError::internal("無法讀取域名防護設定"))?
                .validated()?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DomainRules::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            path: Some(path.into()),
            state: Mutex::new(State {
                rules,
                ..Default::default()
            }),
        })
    }
    pub(crate) fn rules(&self) -> DomainRules {
        self.state.lock().unwrap().rules.clone()
    }
    pub(crate) fn set(&self, rules: DomainRules) -> Result<DomainRules> {
        let rules = rules.validated()?;
        let mut state = self.state.lock().unwrap();
        if rules != state.rules {
            if let Some(path) = &self.path {
                atomic_write(
                    path,
                    &serde_json::to_vec(&rules)
                        .map_err(|_| PluginError::internal("無法儲存域名設定"))?,
                )?;
            }
            state.rules = rules.clone();
            state.generation += 1;
        }
        Ok(rules)
    }
    pub(crate) fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    pub fn authorize(
        &self,
        plugin_id: &str,
        plugin_name: &str,
        host: &str,
        purpose: &'static str,
    ) -> Result<()> {
        self.check(plugin_id, plugin_name, host, purpose, false, None)
    }

    // Allowed navigations are logged by the resource request callback.
    pub fn refuse_redirect(&self, id: &str, name: &str, host: &str) -> bool {
        self.check(id, name, host, "網頁轉址", true, None).is_err()
    }

    pub(crate) fn plugin_domain_decision(&self, id: &str, name: &str, host: &str, purpose: &'static str, declared: bool) -> Result<()> {
        self.check(id, name, host, purpose, false, (!declared).then_some("小果模組未聲明網域"))
    }

    fn check(
        &self,
        plugin_id: &str,
        plugin_name: &str,
        host: &str,
        purpose: &'static str,
        only_denied: bool,
        additional_denial: Option<&'static str>,
    ) -> Result<()> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let mut state = self.state.lock().unwrap();
        let reason = state.rules.denial(&host).or(additional_denial);
        if only_denied && reason.is_none() {
            return Ok(());
        }
        let key = (plugin_id.to_owned(), host.clone());
        if !state.domains.contains_key(&key) {
            if state.domain_order.len() == MAX_DOMAIN_ENTRIES {
                if let Some(oldest) = state.domain_order.pop_front() {
                    state.domains.remove(&oldest);
                }
            }
            state.domain_order.push_back(key.clone());
        }
        let (_, counts) = state.domains.entry(key)
            .or_insert_with(|| (plugin_name.into(), Counts::default()));
        counts.attempts += 1;
        counts.blocked += u64::from(reason.is_some());
        let event = Event {
            at: now(),
            plugin_id: plugin_id.into(),
            plugin_name: plugin_name.into(),
            domain: host.clone(),
            purpose,
            reason,
        };
        if state.recent.len() == 512 {
            state.recent.pop_back();
        }
        state.recent.push_front(event.clone());
        if let Some(reason) = reason {
            if state.blocked.len() == 512 {
                state.blocked.pop_back();
            }
            state.blocked.push_front(event);
            let mut err = PluginError::new("NETWORK", format!("域名防護已攔截 {host}（{reason}）"));
            err.retryable = Some(false);
            err.plugin_id = Some(plugin_id.to_owned());
            return Err(err);
        }
        Ok(())
    }

    pub(crate) fn activity(&self) -> serde_json::Value {
        let state = self.state.lock().unwrap();
        let domains = state.domains.iter().map(|((id,domain),(name,count))| serde_json::json!({
            "pluginId":id,"pluginName":name,"domain":domain,"attempts":count.attempts,"blocked":count.blocked
        })).collect::<Vec<_>>();
        serde_json::json!({"domains":domains,"recent":state.recent,"blocked":state.blocked})
    }

    pub(crate) fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.domains.clear();
        state.domain_order.clear();
        state.recent.clear();
        state.blocked.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn domain_totals_evict_oldest_entries_and_still_enforce_rules() {
        let guard = DomainGuard::default();
        guard.set(DomainRules { whitelist_only: true, ..Default::default() }).unwrap();
        for i in 0..=MAX_DOMAIN_ENTRIES {
            assert!(guard.authorize("fixture", "Fixture", &format!("host-{i}.example"), "API").is_err());
        }
        let activity = guard.activity();
        let rows = activity["domains"].as_array().unwrap();
        assert_eq!(rows.len(), MAX_DOMAIN_ENTRIES);
        assert!(!rows.iter().any(|row| row["domain"] == "host-0.example"));
        assert!(rows.iter().all(|row| row["blocked"] == 1));
    }

    #[test]
    fn rules_survive_restart_but_logs_do_not_and_invalid_updates_are_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.json");
        let guard = DomainGuard::open(&path).unwrap();
        let rules = DomainRules {
            whitelist_only: true,
            blacklist: ["MeDia.Example.Org.".into()].into(),
            whitelist: ["example.org".into(), "bücher.de".into(), "127.0.0.1".into()].into(),
        };
        let saved = guard.set(rules).unwrap();
        for (host, allowed) in [
            ("sub.example.org", true),
            ("notexample.org", false),
            ("x.media.example.org.", false),
            ("media.example.org", false),
            ("www.xn--bcher-kva.de", true),
            ("127.0.0.1", true),
            ("127.0.0.2", false),
        ] {
            assert_eq!(
                guard.authorize("a", "one", host, "圖片").is_ok(),
                allowed,
                "{host}"
            );
        }
        let mut broken = saved.clone();
        broken.blacklist.insert("https://example.com/path".into());
        assert!(guard.set(broken).is_err());
        assert_eq!(guard.rules(), saved);
        let again = DomainGuard::open(&path).unwrap();
        assert_eq!(again.rules(), saved);
        assert_eq!(again.activity()["domains"], serde_json::json!([]));
        for _ in 0..520 {
            guard
                .authorize("b", "two", "ok.example.org", "影音")
                .unwrap();
        }
        let activity = guard.activity();
        assert_eq!(activity["recent"].as_array().unwrap().len(), 512);
        assert_eq!(activity["blocked"].as_array().unwrap().len(), 4);
        assert!(activity["domains"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["pluginId"] == "b" && d["attempts"] == 520));
        guard.clear();
        assert_eq!(guard.rules(), saved);
        let empty = DomainRules {
            whitelist_only: true,
            ..Default::default()
        };
        guard.set(empty).unwrap();
        assert!(guard.authorize("b", "two", "example.org", "API").is_err());
    }
}
