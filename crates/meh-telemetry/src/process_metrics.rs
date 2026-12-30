use sentry::{Hub, metrics, protocol::Unit};
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

const SAMPLE_INTERVAL: Duration = Duration::from_secs(5 * 60);

pub(crate) fn start_sampling(service: &'static str) {
    let hub = Hub::current();
    let sampling = move || sample_forever(service, &hub);
    let _ = thread::Builder::new()
        .name("process-metrics".into())
        .spawn(sampling);
}

fn sample_forever(service: &'static str, hub: &Arc<Hub>) {
    let Some(mut sampler) = ProcessSampler::new() else {
        return;
    };
    let mut before = sampler.read();
    loop {
        thread::sleep(SAMPLE_INTERVAL);
        let now = sampler.read();
        if let (Some(before), Some(now)) = (&before, &now) {
            Hub::run(hub.clone(), || capture(service, before, now));
        }
        before = now;
    }
}

struct ProcessSampler {
    system: System,
    own: Pid,
    started: Instant,
}

struct Sample {
    at: Instant,
    cpu_time: Duration,
    memory_bytes: u64,
    uptime_seconds: u64,
}

impl ProcessSampler {
    fn new() -> Option<Self> {
        Some(Self {
            system: System::new().ok()?,
            own: sysinfo::get_current_pid().ok()?,
            started: Instant::now(),
        })
    }

    fn read(&mut self) -> Option<Sample> {
        let what = ProcessRefreshKind::nothing().with_cpu().with_memory();
        let own = ProcessesToUpdate::Some(&[self.own]);
        self.system.refresh_processes_specifics(own, true, what);
        let process = self.system.process(self.own)?;
        Some(Sample {
            at: Instant::now(),
            cpu_time: Duration::from_millis(process.accumulated_cpu_time()),
            memory_bytes: process.memory(),
            uptime_seconds: self.started.elapsed().as_secs(),
        })
    }
}

impl Sample {
    fn cores_used_since(&self, before: &Self) -> f64 {
        let elapsed = self.at.saturating_duration_since(before.at).as_secs_f64();
        let spent = self.cpu_time.saturating_sub(before.cpu_time).as_secs_f64();
        if elapsed > 0. { spent / elapsed } else { 0. }
    }
}

fn capture(service: &'static str, before: &Sample, now: &Sample) {
    metrics::distribution("process.memory.usage", now.memory_bytes as f64)
        .unit(Unit::Byte)
        .attribute("service.name", service)
        .attribute("process.uptime", now.uptime_seconds)
        .capture();
    metrics::distribution("meh.process.cpu.cores", now.cores_used_since(before))
        .attribute("service.name", service)
        .attribute("process.uptime", now.uptime_seconds)
        .capture();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Receiver, Uuid,
        outbox::{Reader, repacked},
    };
    use serde_json::Value;
    use std::collections::BTreeMap;

    #[test]
    fn it_tells_us_what_a_process_uses_and_which_install_it_is() {
        let start = Instant::now();
        let before = Sample {
            at: start,
            cpu_time: Duration::ZERO,
            memory_bytes: 0,
            uptime_seconds: 0,
        };
        let now = Sample {
            at: start + SAMPLE_INTERVAL,
            cpu_time: SAMPLE_INTERVAL * 2,
            memory_bytes: 850 << 20,
            uptime_seconds: 300,
        };
        let envelopes = sentry::test::with_captured_envelopes(|| capture("mehd", &before, &now));
        let mut receiver = Receiver::at("https://key@example.com/7").unwrap();
        receiver.is_for(Uuid::from_u128(7));
        let mut values = BTreeMap::new();
        for envelope in &envelopes {
            let sent = repacked(envelope, &receiver, Reader::Us).unwrap();
            let sent = String::from_utf8(sent).unwrap();
            let body: Value = serde_json::from_str(sent.lines().nth(2).unwrap()).unwrap();
            for metric in body["items"].as_array().unwrap() {
                let about = &metric["attributes"];
                assert_eq!(about["service.name"]["value"], "mehd");
                assert_eq!(about["process.uptime"]["value"], 300);
                assert_eq!(about["user.id"]["value"], Uuid::from_u128(7).to_string());
                assert!(about["session.id"]["value"].is_string());
                assert!(about["os.name"]["value"].is_string());
                let name = metric["name"].as_str().unwrap().to_owned();
                values.insert(name, metric["value"].as_f64().unwrap());
            }
        }
        let expected = [
            ("meh.process.cpu.cores".to_owned(), 2.),
            ("process.memory.usage".to_owned(), f64::from(850 << 20)),
        ];
        assert_eq!(values, expected.into());
    }

    #[test]
    fn it_reads_the_memory_and_the_cpu_time_of_this_process() {
        let mut sampler = ProcessSampler::new().unwrap();
        let before = sampler.read().unwrap();
        assert_eq!(before.uptime_seconds, 0, "an update keeps the process");
        assert!(before.memory_bytes > 1 << 20, "{}", before.memory_bytes);
        let now = loop {
            let now = sampler.read().unwrap();
            if now.cpu_time > before.cpu_time {
                break now;
            }
        };
        assert!(now.cores_used_since(&before) > 0.);
    }

    #[test]
    fn a_busy_core_counts_as_one_however_many_there_are() {
        let start = Instant::now();
        let sample = |seconds, cpu_seconds| Sample {
            at: start + Duration::from_secs(seconds),
            cpu_time: Duration::from_secs(cpu_seconds),
            memory_bytes: 0,
            uptime_seconds: seconds,
        };
        let before = sample(0, 100);
        assert_eq!(sample(300, 400).cores_used_since(&before), 1.);
        assert_eq!(sample(300, 100).cores_used_since(&before), 0.);
        assert_eq!(before.cores_used_since(&before), 0.);
    }
}
