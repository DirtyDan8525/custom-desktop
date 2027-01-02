//! How busy the PC is.

use std::collections::BTreeMap;

use crate::weather::Units;
use crate::widget::Value;

/// Everything from 0 to 1. `None` is something this PC cannot measure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    /// In Celsius. There is none for the processor: that would take a kernel driver.
    pub gpu_temp: Option<f64>,
    pub memory: Option<f64>,
}

impl Reading {
    /// Whole percents and degrees, so that tiny changes do not redraw anything.
    pub fn rounded(self) -> Self {
        let percent = |part: Option<f64>| part.map(|part| (part.clamp(0.0, 1.0) * 100.0).round() / 100.0);
        Self {
            cpu: percent(self.cpu),
            gpu: percent(self.gpu),
            gpu_temp: self.gpu_temp.map(f64::round),
            memory: percent(self.memory),
        }
    }

    /// Everything under `system` in docs/widgets.md.
    pub fn values(&self, units: Units) -> Value {
        let parts = [
            ("cpu", "Processor", "processor", self.cpu, None),
            ("gpu", "Graphics", "graphics", self.gpu, self.gpu_temp),
            ("memory", "Memory", "memory", self.memory, None),
        ];
        let mut values = BTreeMap::new();
        let mut list = vec![];
        for (id, name, icon, usage, temp) in parts {
            let Some(usage) = usage else { continue };
            let temp = temp.map_or(Value::Nothing, |temp| units.temperature(temp).into());
            let part = Value::map([
                ("name", name.into()),
                ("icon", icon.into()),
                ("use", usage.into()),
                ("temp", temp),
            ]);
            list.push(part.clone());
            values.insert(id.to_owned(), part);
        }
        values.insert("parts".into(), Value::List(list));
        Value::Map(values)
    }
}

/// How long all processor cores together did something and nothing, since the PC started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    /// Includes the idle time.
    pub total: u64,
}

impl CpuTimes {
    /// `None` if no time passed in between.
    pub fn usage_since(self, before: Self) -> Option<f64> {
        let total = self.total.checked_sub(before.total).filter(|total| *total > 0)?;
        let idle = self.idle.saturating_sub(before.idle).min(total);
        Some(1.0 - idle as f64 / total as f64)
    }
}

/// The busiest graphics card, counted like Task Manager does: as busy as its busiest engine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gpu {
    /// The high half, and then the low half.
    pub luid: (u32, u32),
    pub usage: f64,
}

/// `engines` are Windows' "GPU Engine" counters, one for each program and engine, in percent.
pub fn busiest_gpu<'a>(engines: impl IntoIterator<Item = (&'a str, f64)>) -> Option<Gpu> {
    let mut busy: BTreeMap<_, f64> = BTreeMap::new();
    for (name, percent) in engines {
        if let Some(engine) = engine(name).filter(|_| percent.is_finite()) {
            *busy.entry(engine).or_default() += percent;
        }
    }
    let mut best: Option<Gpu> = None;
    for ((luid, _), percent) in busy {
        let usage = (percent / 100.0).clamp(0.0, 1.0);
        if best.is_none_or(|best| usage > best.usage) {
            best = Some(Gpu { luid, usage });
        }
    }
    best
}

/// The card and the engine in `pid_8_luid_0x00000000_0x0000C2E1_phys_0_eng_3_engtype_Copy`.
fn engine(name: &str) -> Option<((u32, u32), &str)> {
    let (_, rest) = name.split_once("luid_0x")?;
    let (high, rest) = rest.split_once("_0x")?;
    let (low, rest) = rest.split_once('_')?;
    let (engine, _) = rest.split_once("_engtype").unwrap_or((rest, ""));
    Some(((u32::from_str_radix(high, 16).ok()?, u32::from_str_radix(low, 16).ok()?), engine))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::ICONS;

    #[test]
    fn has_the_documented_names() {
        let all = Reading { cpu: Some(0.256), gpu: Some(1.2), gpu_temp: Some(50.4), memory: Some(0.5) };
        let value = all.rounded().values(Units::Fahrenheit);
        let number = |path: &str| value.at(path).and_then(|value| value.number());
        assert_eq!(
            (number("cpu.use"), number("gpu.use"), number("memory.use")),
            (Some(0.26), Some(1.0), Some(0.5))
        );
        assert_eq!((number("gpu.temp"), number("cpu.temp")), (Some(122.0), None));
        assert_eq!(number("parts.1.temp"), Some(122.0));
        for at in 0..3 {
            let Some(Value::Map(part)) = value.at(&format!("parts.{at}")).map(|part| part.into_owned())
            else {
                panic!()
            };
            assert_eq!(part.keys().collect::<Vec<_>>(), ["icon", "name", "temp", "use"]);
            assert!(matches!(&part["icon"], Value::Text(icon) if ICONS.contains(&icon.as_str())));
        }
    }

    #[test]
    fn what_cannot_be_measured_is_left_out() {
        let value = Reading { memory: Some(0.5), ..Reading::default() }.values(Units::Celsius);
        assert!(value.at("cpu").is_none() && value.at("gpu").is_none());
        assert!(value.at("parts.0").is_some() && value.at("parts.1").is_none());
    }

    #[test]
    fn processor_use_between_two_moments() {
        let before = CpuTimes { idle: 100, total: 200 };
        assert_eq!(CpuTimes { idle: 175, total: 300 }.usage_since(before), Some(0.25));
        assert_eq!(CpuTimes { idle: 301, total: 400 }.usage_since(before), Some(0.0));
        assert_eq!(before.usage_since(before), None);
        assert_eq!(CpuTimes::default().usage_since(before), None);
    }

    #[test]
    fn a_card_is_as_busy_as_its_busiest_engine() {
        let engines = [
            ("pid_8_luid_0x00000000_0x0000C2E1_phys_0_eng_0_engtype_3D", 20.0),
            ("pid_9_luid_0x00000000_0x0000C2E1_phys_0_eng_0_engtype_3D", 15.0),
            ("pid_9_luid_0x00000000_0x0000C2E1_phys_0_eng_3_engtype_Copy", 30.0),
            ("pid_9_luid_0x00000001_0x0000000A_phys_0_eng_0_engtype_3D", 34.0),
            ("pid_9_luid_0x00000001_0x0000000A_phys_0_eng_0_engtype_3D", f64::NAN),
            ("something else", 99.0),
        ];
        assert_eq!(busiest_gpu(engines), Some(Gpu { luid: (0, 0xC2E1), usage: 0.35 }));
        assert_eq!(busiest_gpu([(engines[3].0, 250.0)]), Some(Gpu { luid: (1, 10), usage: 1.0 }));
        assert_eq!(busiest_gpu([]), None);
    }
}
