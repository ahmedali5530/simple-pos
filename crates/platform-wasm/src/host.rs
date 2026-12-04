use serde_json::Value;

/// Host services available to a sandbox guest during an invoke.
pub trait HostCallbacks: Send {
    fn log(&self, level: &str, message: &str);
    fn settings_get(&self) -> Result<String, String>;
    fn settings_put(&self, document: &str) -> Result<(), String>;
    fn capability_invoke(&self, id: &str, input: &str) -> Result<String, String>;
    fn entity_list(&self, entity: &str, query: &str) -> Result<String, String>;
    fn entity_get(&self, entity: &str, id: &str) -> Result<String, String>;
    fn entity_upsert(&self, entity: &str, document: &str) -> Result<String, String>;
    fn entity_delete(&self, entity: &str, id: &str) -> Result<(), String>;
    fn http_fetch(
        &self,
        _method: &str,
        _url: &str,
        _headers: &str,
        _body: &str,
    ) -> Result<String, String> {
        Err("http egress is not allowed for this package".into())
    }
}

/// When true, entity writes / settings.put / capabilities / http fail (pure adjust-bill).
#[derive(Debug, Clone, Copy)]
pub struct PureMode(pub bool);

/// In-memory host for unit tests.
#[derive(Default)]
pub struct MemoryHost {
    pub settings: std::sync::Mutex<String>,
    pub entities: std::sync::Mutex<std::collections::BTreeMap<(String, String), Value>>,
    pub pure: bool,
}

impl HostCallbacks for MemoryHost {
    fn log(&self, level: &str, message: &str) {
        tracing::debug!(level, message, "sandbox log");
    }

    fn settings_get(&self) -> Result<String, String> {
        Ok(self.settings.lock().map_err(|e| e.to_string())?.clone())
    }

    fn settings_put(&self, document: &str) -> Result<(), String> {
        if self.pure {
            return Err("settings.put disabled in pure adjust-bill".into());
        }
        *self.settings.lock().map_err(|e| e.to_string())? = document.to_string();
        Ok(())
    }

    fn capability_invoke(&self, _id: &str, _input: &str) -> Result<String, String> {
        if self.pure {
            return Err("capabilities disabled in pure adjust-bill".into());
        }
        Err("capabilities.invoke is not allowlisted for this package".into())
    }

    fn entity_list(&self, entity: &str, _query: &str) -> Result<String, String> {
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        let map = self.entities.lock().map_err(|e| e.to_string())?;
        let rows: Vec<Value> = map
            .iter()
            .filter(|((e, _), _)| e == entity)
            .map(|((_, _), doc)| doc.clone())
            .collect();
        serde_json::to_string(&rows).map_err(|e| e.to_string())
    }

    fn entity_get(&self, entity: &str, id: &str) -> Result<String, String> {
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        let map = self.entities.lock().map_err(|e| e.to_string())?;
        map.get(&(entity.to_string(), id.to_string()))
            .map(|v| v.to_string())
            .ok_or_else(|| format!("entity {entity}/{id} not found"))
    }

    fn entity_upsert(&self, entity: &str, document: &str) -> Result<String, String> {
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        let value: Value =
            serde_json::from_str(document).map_err(|e| format!("invalid entity JSON: {e}"))?;
        let id = value
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "entity document needs string id".to_string())?
            .to_string();
        self.entities
            .lock()
            .map_err(|e| e.to_string())?
            .insert((entity.to_string(), id), value.clone());
        Ok(value.to_string())
    }

    fn entity_delete(&self, entity: &str, id: &str) -> Result<(), String> {
        if self.pure {
            return Err("entities disabled in pure adjust-bill".into());
        }
        self.entities
            .lock()
            .map_err(|e| e.to_string())?
            .remove(&(entity.to_string(), id.to_string()));
        Ok(())
    }

    fn http_fetch(
        &self,
        _method: &str,
        _url: &str,
        _headers: &str,
        _body: &str,
    ) -> Result<String, String> {
        if self.pure {
            return Err("http disabled in pure adjust-bill".into());
        }
        Err("http.fetch is not allowlisted for this package".into())
    }
}
