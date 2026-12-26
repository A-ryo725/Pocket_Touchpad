use std::sync::Arc;

use super::Source;

pub fn source() -> Source {
    Arc::new(|_, _| Err("このOSでは画面を映せません".into()))
}
