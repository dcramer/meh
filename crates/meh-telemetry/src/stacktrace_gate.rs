use sentry::{
    ClientOptions, Integration, apply_defaults,
    protocol::{Event, Stacktrace},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone)]
pub struct StacktraceGate {
    is_over: Arc<AtomicBool>,
    is_on: fn() -> bool,
}

impl StacktraceGate {
    pub fn new(is_on: fn() -> bool) -> Self {
        let is_over = Arc::default();
        Self { is_over, is_on }
    }

    pub fn without_a_stack(&self, options: ClientOptions) -> ClientOptions {
        let mut options = apply_defaults(options);
        options.integrations.insert(0, Arc::new(self.clone()));
        options.default_integrations(false)
    }

    pub fn is_over(&self) {
        self.is_over.store(true, Ordering::Relaxed);
    }
}

impl Integration for StacktraceGate {
    fn name(&self) -> &'static str {
        "starting"
    }

    fn process_event(
        &self,
        mut event: Event<'static>,
        _: &ClientOptions,
    ) -> Option<Event<'static>> {
        if !self.is_over.load(Ordering::Relaxed) || !(self.is_on)() {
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
    fn a_stack_is_only_made_once_it_has_started_and_if_somebody_gets_it() {
        for is_on in [|| true, || false] {
            let starting = StacktraceGate::new(is_on);
            let options = ClientOptions::new().attach_stacktrace(true);
            let client = Client::with_options(starting.without_a_stack(options));
            let has_a_stack = || {
                let event = Event::default();
                let all = client.options().integrations.iter();
                let event = all.fold(event, |event, one| {
                    one.process_event(event, client.options()).unwrap()
                });
                event.threads.iter().any(|it| it.stacktrace.is_some())
            };
            assert!(!has_a_stack());
            starting.is_over();
            assert_eq!(has_a_stack(), is_on());
        }
    }
}
