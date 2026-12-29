use meh_proto::compat_serde::if_known;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::ops::Not;

pub const TAG: &str = "gpu";
const MOST_GPUS: usize = 16;
const LONGEST_NAME: usize = 80;
const GIB: u64 = 1 << 30;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hardware {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    pub gpus: Option<Vec<Gpu>>,
    #[serde(skip_serializing_if = "Not::not")]
    pub still_looking: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gpu {
    #[serde(deserialize_with = "if_known")]
    pub maker: Option<Maker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    pub memory_gb: Option<u32>,
    pub shares_system_memory: Option<bool>,
    pub driver: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
    #[serde(deserialize_with = "if_known")]
    pub driver_runs_on: Option<RunsOn>,
    #[serde(deserialize_with = "if_known")]
    pub compute: Option<Compute>,
    #[serde(deserialize_with = "those_known_if_any")]
    pub threads_can_use_it_for: Option<Vec<Use>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Maker {
    Amd,
    Apple,
    Intel,
    Nvidia,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunsOn {
    Linux,
    Macos,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compute {
    Cuda,
    Rocm,
    Metal,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Use {
    Compute,
    Drawing,
}

fn those_known_if_any<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Vec<Use>>, D::Error> {
    let Some(said) = if_known::<_, Vec<Value>>(from)? else {
        return Ok(None);
    };
    let is_none = said.is_empty();
    let known = said
        .into_iter()
        .filter_map(|one| serde_json::from_value(one).ok());
    let known: Vec<_> = known.collect();
    Ok((is_none || !known.is_empty()).then_some(known))
}

pub fn whole_gb(bytes: u64) -> u32 {
    let whole = bytes.saturating_add(GIB / 2) / GIB;
    u32::try_from(whole).unwrap_or(u32::MAX)
}

fn cut(text: &mut String) {
    let plain = text.chars().filter(|letter| !letter.is_control());
    *text = plain.take(LONGEST_NAME).collect();
}

impl Hardware {
    pub fn in_short(mut self) -> Self {
        let gpus = self.gpus.iter_mut().flatten();
        let of_a_gpu = gpus.flat_map(|gpu| {
            let Gpu {
                name,
                architecture,
                driver,
                driver_version,
                ..
            } = gpu;
            [name, architecture, driver, driver_version]
        });
        let texts = [&mut self.system, &mut self.cpu]
            .into_iter()
            .chain(of_a_gpu);
        texts.flatten().for_each(cut);
        if let Some(gpus) = &mut self.gpus {
            gpus.truncate(MOST_GPUS);
        }
        self
    }

    pub fn threads_can_run_cuda_or_rocm(&self) -> bool {
        let mut gpus = self.gpus.iter().flatten();
        gpus.any(|gpu| {
            let uses = gpu.threads_can_use_it_for.as_deref().unwrap_or_default();
            matches!(gpu.compute, Some(Compute::Cuda | Compute::Rocm))
                && uses.contains(&Use::Compute)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_is_null_and_none_is_empty() {
        let read = |said: Value| serde_json::from_value::<Hardware>(said).unwrap();
        assert_eq!(read(json!({})).gpus, None);
        assert_eq!(read(json!({"gpus": []})).gpus, Some(vec![]));
        assert_eq!(json!(Hardware::default()), json!({"gpus": null}));
        let unknown = json!({
            "maker": null, "memory_gb": null, "shares_system_memory": null, "driver": null,
            "driver_runs_on": null, "compute": null, "threads_can_use_it_for": null
        });
        assert_eq!(json!(Gpu::default()), unknown);
    }

    #[test]
    fn what_a_newer_device_says_is_unknown_and_the_rest_still_counts() {
        let gpu: Gpu = serde_json::from_value(json!({
            "maker": "moore_threads", "name": "S80", "memory_gb": 16, "driver_runs_on": "haiku",
            "compute": "musa", "threads_can_use_it_for": ["compute", "dreaming"], "colour": "red"
        }))
        .unwrap();
        let expected = Gpu {
            name: Some("S80".into()),
            memory_gb: Some(16),
            threads_can_use_it_for: Some(vec![Use::Compute]),
            ..Gpu::default()
        };
        assert_eq!(gpu, expected);
        let uses = |said: Value| {
            let gpu = json!({ "threads_can_use_it_for": said });
            let gpu: Gpu = serde_json::from_value(gpu).unwrap();
            gpu.threads_can_use_it_for
        };
        assert_eq!(uses(json!(["dreaming"])), None, "it's something, not none");
        assert_eq!(uses(json!([])), Some(vec![]));
        assert_eq!(uses(json!("all")), None);
    }

    #[test]
    fn a_device_cant_say_more_than_fits() {
        let long = Some(format!("a\u{1b}\n{}", "é".repeat(200)));
        let gpu = Gpu {
            name: long.clone(),
            driver: long.clone(),
            ..Gpu::default()
        };
        let hardware = Hardware {
            system: long.clone(),
            cpu: long,
            gpus: Some(vec![gpu; 40]),
            still_looking: false,
        };
        let short = hardware.in_short();
        let expected = Some(format!("a{}", "é".repeat(LONGEST_NAME - 1)));
        let gpus = short.gpus.unwrap();
        assert_eq!(
            (short.system, short.cpu),
            (expected.clone(), expected.clone())
        );
        assert_eq!(gpus.len(), MOST_GPUS);
        assert!(
            gpus.iter()
                .all(|gpu| gpu.name == expected && gpu.driver == expected)
        );
    }

    #[test]
    fn only_what_threads_can_compute_on_with_cuda_or_rocm_counts() {
        let has = |compute, uses: &[Use]| {
            let gpu = Gpu {
                compute,
                threads_can_use_it_for: Some(uses.to_vec()),
                ..Gpu::default()
            };
            let hardware = Hardware {
                gpus: Some(vec![Gpu::default(), gpu]),
                ..Hardware::default()
            };
            hardware.threads_can_run_cuda_or_rocm()
        };
        assert!(has(Some(Compute::Cuda), &[Use::Compute, Use::Drawing]));
        assert!(has(Some(Compute::Rocm), &[Use::Compute]));
        assert!(
            !has(Some(Compute::Rocm), &[Use::Drawing]),
            "it can't be opened"
        );
        assert!(!has(Some(Compute::Metal), &[Use::Compute]), "that's a Mac");
        assert!(!has(None, &[Use::Compute]));
        assert!(!Hardware::default().threads_can_run_cuda_or_rocm());
    }

    #[test]
    fn memory_is_in_whole_gb() {
        assert_eq!(whole_gb(67_153_973_248), 63);
        assert_eq!(whole_gb(81_559 << 20), 80);
        assert_eq!(whole_gb(12 << 30), 12);
    }
}
