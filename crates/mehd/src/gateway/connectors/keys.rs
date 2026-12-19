use super::super::{Core, components::connectors::KEY as KIND};

pub(super) const LONGEST_FROM: usize = 100;

impl Core {
    pub(in crate::gateway) fn keep_new_keys(&mut self) {
        let secrets = &self.secrets;
        let is_kept = |name: &str| !secrets.waits(name) && secrets.called(name).is_some();
        let kept = self.new_keys.extract_if(.., |name, _| is_kept(name));
        for (name, key) in kept {
            if let Err(error) = self.store.keep(KIND, &name, Some(&key)) {
                meh_telemetry::report!(error, "couldn't save where a connector's key is from");
            }
            self.parts.connectors.keys.insert(name, key);
        }
    }

    pub(in crate::gateway) fn forget_unused_new_keys(&mut self) {
        let secrets = &self.secrets;
        self.new_keys.retain(|name, _| secrets.waits(name));
    }
}
