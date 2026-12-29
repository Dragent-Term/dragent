//! Tells the open screens that an agent said something new about its models
//! or effort levels, so what they show is never left behind.

use std::sync::{Mutex, PoisonError};

use async_channel::{Receiver, Sender, TrySendError};

static LISTENERS: Mutex<Vec<Sender<()>>> = Mutex::new(Vec::new());

/// Something arrives here after every change. Several at once arrive as one.
pub(crate) fn listen() -> Receiver<()> {
    let (sender, receiver) = async_channel::bounded(1);
    LISTENERS.lock().unwrap_or_else(PoisonError::into_inner).push(sender);
    receiver
}

pub(crate) fn tell() {
    let mut listeners = LISTENERS.lock().unwrap_or_else(PoisonError::into_inner);
    listeners.retain(|listener| !matches!(listener.try_send(()), Err(TrySendError::Closed(_))));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listener_hears_that_something_changed() {
        let news = listen();
        tell();
        tell();
        assert!(news.try_recv().is_ok());
    }
}
