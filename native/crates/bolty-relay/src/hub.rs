use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

/// Live `/events` connections per device. A watch channel coalesces bursts into one ping.
#[derive(Clone, Default)]
pub struct Hub {
    devices: Arc<Mutex<HashMap<String, watch::Sender<u64>>>>,
}

pub struct Subscription {
    pub rx: watch::Receiver<u64>,
    _guard: Guard,
}

struct Guard {
    hub: Hub,
    id: String,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let mut devices = self.hub.devices.lock().unwrap();
        if devices
            .get(&self.id)
            .is_some_and(|tx| tx.receiver_count() == 0)
        {
            devices.remove(&self.id);
        }
    }
}

impl Hub {
    pub fn subscribe(&self, id: &str) -> Subscription {
        let rx = self
            .devices
            .lock()
            .unwrap()
            .entry(id.to_owned())
            .or_insert_with(|| watch::channel(0).0)
            .subscribe();
        Subscription {
            rx,
            _guard: Guard {
                hub: self.clone(),
                id: id.to_owned(),
            },
        }
    }

    /// Returns whether the device had a live connection.
    pub fn notify(&self, id: &str) -> bool {
        match self.devices.lock().unwrap().get(id) {
            Some(tx) => {
                tx.send_modify(|n| *n = n.wrapping_add(1));
                tx.receiver_count() > 0
            }
            None => false,
        }
    }

    /// Ends the device's open streams.
    pub fn disconnect(&self, id: &str) {
        self.devices.lock().unwrap().remove(id);
    }
}
