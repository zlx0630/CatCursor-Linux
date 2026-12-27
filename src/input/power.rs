//! 只读 `/sys/class/power_supply` 监听主电源插拔与低电量状态（跳过鼠标等外设电池）。
use crate::{Event, Sender};
use async_io::{Async, Timer};
use futures_lite::future;
use std::fs;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

const POWER_DIR: &str = "/sys/class/power_supply";
const POLL_INTERVAL: Duration = Duration::from_secs(2);
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(5);
const LOW_BATTERY_PCT: u8 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PowerState {
    pub ac_online: Option<bool>,
    pub low_battery: bool,
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_owned())
}

/// 解析 power_supply 目录，忽略 `scope=Device` 外设电池和 USB 端口。
/// @param dir sysfs `power_supply` 根目录
/// @return 主机电源与低电量状态；无系统电源信息时返回 `None`
pub(crate) fn read_power_dir(dir: &Path) -> Option<PowerState> {
    let entries = fs::read_dir(dir).ok()?;
    let mut mains_online: Option<bool> = None;
    let mut has_battery = false;
    let mut any_charging = false;
    let mut min_cap: Option<u8> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if read_trimmed(&path.join("scope")).as_deref() == Some("Device") {
            continue;
        }
        match read_trimmed(&path.join("type")).as_deref() {
            Some("Mains") => {
                if let Some(online) = read_trimmed(&path.join("online")) {
                    let on = online == "1";
                    mains_online = Some(mains_online.unwrap_or(false) || on);
                }
            }
            Some("Battery") => {
                has_battery = true;
                if read_trimmed(&path.join("status")).as_deref() == Some("Charging") {
                    any_charging = true;
                }
                if let Some(cap) = read_trimmed(&path.join("capacity"))
                    .and_then(|s| s.parse::<u8>().ok())
                {
                    min_cap = Some(min_cap.map_or(cap, |cur| cur.min(cap)));
                }
            }
            _ => {}
        }
    }

    if mains_online.is_none() && !has_battery {
        return None;
    }
    let ac_online = mains_online.or_else(|| has_battery.then_some(any_charging));
    let low_battery = min_cap.is_some_and(|c| c <= LOW_BATTERY_PCT) && ac_online != Some(true);
    Some(PowerState {
        ac_online,
        low_battery,
    })
}

/// 后台轮询主电源状态变化，收到停止信号立即退出。
pub(super) async fn listen(stop: UnixStream, sender: Sender) -> std::io::Result<()> {
    let stop = Async::new(stop)?;
    let root = Path::new(POWER_DIR);
    let mut prev = read_power_dir(root);
    if let Some(s) = prev
        && !sender.send(Event::Power {
            plugged: None,
            low_battery: s.low_battery,
        })
    {
        return Ok(());
    }
    loop {
        let wait = if prev.is_none() {
            IDLE_POLL_INTERVAL
        } else {
            POLL_INTERVAL
        };
        let stopped = future::or(
            async {
                let _ = stop.readable().await;
                true
            },
            async {
                Timer::after(wait).await;
                false
            },
        )
        .await;
        if stopped {
            return Ok(());
        }
        let Some(next) = read_power_dir(root) else {
            continue;
        };
        if prev != Some(next) {
            let plugged = if prev.and_then(|p| p.ac_online) != next.ac_online {
                next.ac_online
            } else {
                None
            };
            if (plugged.is_some() || prev.is_none_or(|p| p.low_battery != next.low_battery))
                && !sender.send(Event::Power {
                    plugged,
                    low_battery: next.low_battery,
                })
            {
                return Ok(());
            }
            prev = Some(next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_power_dir(tag: &str) -> std::path::PathBuf {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "catcursor-power-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_entry(dir: &Path, name: &str, files: &[(&str, &str)]) {
        let p = dir.join(name);
        fs::create_dir_all(&p).unwrap();
        for (k, v) in files {
            fs::write(p.join(k), v).unwrap();
        }
    }

    #[test]
    fn read_power_dir_filters_device_scope_and_reports_states() {
        let empty = temp_power_dir("empty");
        assert_eq!(read_power_dir(&empty), None);
        let _ = fs::remove_dir_all(&empty);

        let dir = temp_power_dir("ac");
        write_entry(&dir, "ADP0", &[("type", "Mains\n"), ("online", "1\n")]);
        write_entry(
            &dir,
            "BAT0",
            &[
                ("type", "Battery\n"),
                ("capacity", "77\n"),
                ("status", "Not charging\n"),
            ],
        );
        write_entry(
            &dir,
            "hidpp_battery_0",
            &[
                ("type", "Battery\n"),
                ("scope", "Device\n"),
                ("capacity", "5\n"),
                ("status", "Discharging\n"),
            ],
        );
        assert_eq!(
            read_power_dir(&dir),
            Some(PowerState {
                ac_online: Some(true),
                low_battery: false,
            })
        );

        // 拔掉电源且系统电池低于 20% 才触发低电量。
        fs::write(dir.join("ADP0/online"), "0\n").unwrap();
        fs::write(dir.join("BAT0/capacity"), "18\n").unwrap();
        fs::write(dir.join("BAT0/status"), "Discharging\n").unwrap();
        assert_eq!(
            read_power_dir(&dir),
            Some(PowerState {
                ac_online: Some(false),
                low_battery: true,
            })
        );

        // 插回电源后即使电量仍低也不再提示低电量犯困。
        fs::write(dir.join("ADP0/online"), "1\n").unwrap();
        assert_eq!(
            read_power_dir(&dir),
            Some(PowerState {
                ac_online: Some(true),
                low_battery: false,
            })
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
