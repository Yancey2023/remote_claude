use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct PendingRequest {
    pub connection_id: String,
    pub device_id: String,
    pub client_request_id: Option<String>,
    expires: Instant,
}

#[derive(Clone, Default)]
pub struct RequestBroker(Arc<Mutex<HashMap<String, PendingRequest>>>);

impl RequestBroker {
    pub fn insert(
        &self,
        id: String,
        connection_id: String,
        device_id: String,
        client_request_id: Option<String>,
    ) -> Result<(), String> {
        let mut requests = self.0.lock().map_err(|_| "request broker unavailable")?;
        requests.retain(|_, request| request.expires > Instant::now());
        if requests.len() >= 1024 {
            return Err("too many pending directory requests".into());
        }
        requests.insert(
            id,
            PendingRequest {
                connection_id,
                device_id,
                client_request_id,
                expires: Instant::now() + Duration::from_secs(30),
            },
        );
        Ok(())
    }

    pub fn complete(&self, id: &str, device_id: &str) -> Option<PendingRequest> {
        let mut requests = self.0.lock().ok()?;
        let request = requests.get(id)?;
        if request.device_id != device_id || request.expires <= Instant::now() {
            return None;
        }
        requests.remove(id)
    }

    pub fn remove_connection(&self, id: &str) {
        if let Ok(mut requests) = self.0.lock() {
            requests.retain(|_, r| r.connection_id != id && r.expires > Instant::now());
        }
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut requests) = self.0.lock() {
            requests.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responses_are_device_scoped_and_connection_cleanup_isolated() {
        let broker = RequestBroker::default();
        broker
            .insert(
                "r".into(),
                "tab-a".into(),
                "device-a".into(),
                Some("client-r".into()),
            )
            .unwrap();
        assert!(broker.complete("r", "device-b").is_none());
        broker.remove_connection("tab-b");
        assert_eq!(
            broker
                .complete("r", "device-a")
                .unwrap()
                .client_request_id
                .as_deref(),
            Some("client-r")
        );
        assert!(broker.complete("r", "device-a").is_none());
    }
}
