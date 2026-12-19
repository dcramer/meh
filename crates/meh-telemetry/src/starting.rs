use sentry::{
    ClientOptions, Integration, apply_defaults,
    protocol::{Event, Stacktrace},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Default)]
pub struct Starting {
    is_over: Arc<AtomicBool>,
}

impl Starting {
    pub fn without_a_stack(&self, options: ClientOptions) -> ClientOptions {
        let mut options = apply_defaults(options);
        options.integrations.insert(0, Arc::new(self.clone()));
        options.default_integrations(false)
    }

    pub fn is_over(&self) {
        self.is_over.store(true, Ordering::Relaxed);
    }
}

impl Integration for Starting {
    fn name(&self) -> &'static str {
        "starting"
    }

    fn process_event(
        &self,
        mut event: Event<'static>,
        _: &ClientOptions,
    ) -> Option<Event<'static>> {
        if !self.is_over.load(Ordering::Relaxed) {
            let already_has_one = Stacktrace::default();
            event.stacktrace = Some(already_has_one);
        }
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentry::Client;

    #[test]
    fn a_stack_is_only_made_once_it_has_started() {
        let starting = Starting::default();
        let options = ClientOptions::new().attach_stacktrace(true);
        let client = Client::with_options(starting.without_a_stack(options));
        let seen = || {
            let event = Event::default();
            let all = client.options().integrations.iter();
            all.fold(event, |event, one| {
                one.process_event(event, client.options()).unwrap()
            })
        };
        assert!(seen().threads.is_empty());
        starting.is_over();
        assert!(seen().threads[0].stacktrace.is_some());
    }
}
