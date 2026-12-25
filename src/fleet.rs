use std::process::Command;
use std::time::Duration;

use crate::{config, process};

const DATABASE: &str = "file:/opt/uptime-kuma/data/kuma.db?mode=ro";
const POLL_SECONDS: f64 = 120.0;
const LIMIT: Duration = Duration::from_secs(20);
const NAMES_SHOWN: usize = 4;

// No quotes: this passes through ssh, pct exec and sqlite3, and each would need its own escaping.
const QUERY: &str = "with last as (select monitor_id, max(time) mt from heartbeat group by monitor_id), \
    cur as (select m.name nm, h.status st from monitor m \
    join last l on l.monitor_id=m.id \
    join heartbeat h on h.monitor_id=m.id and h.time=l.mt \
    where m.active=1 \
    and m.id not in (select parent from monitor where parent is not null)) \
    select 1, st, count(*) from cur group by st \
    union all select 2, nm, 0 from cur where st=0;";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fleet {
    up: u64,
    down: u64,
    pending: u64,
    maintenance: u64,
    down_names: Vec<String>,
    error: String,
}

pub struct Settings {
    host: String,
    container: String,
    database: String,
    pub poll_seconds: f64,
}

impl Settings {
    pub fn load() -> Self {
        let file = config::settings("fleet.env");
        let setting = |name: &str| {
            let set = std::env::var(name).ok().filter(|value| !value.is_empty());
            set.or_else(|| file.iter().rfind(|(key, _)| key == name).map(|(_, value)| value.clone()))
        };
        Self {
            host: setting("NOWPLAYING_PVE_HOST").unwrap_or_default(),
            container: setting("NOWPLAYING_KUMA_CTID").unwrap_or_default(),
            database: setting("NOWPLAYING_KUMA_DB").unwrap_or_else(|| DATABASE.to_string()),
            poll_seconds: setting("NOWPLAYING_FLEET_POLL").and_then(|set| set.parse().ok()).unwrap_or(POLL_SECONDS),
        }
    }
}

impl Fleet {
    fn failed(error: impl Into<String>) -> Self {
        Self { error: error.into(), ..Self::default() }
    }

    pub fn healthy(&self) -> bool {
        self.down == 0 && self.error.is_empty()
    }

    pub fn summary(&self) -> (String, String) {
        if !self.error.is_empty() {
            return ("fleet status unavailable".to_string(), self.error.chars().take(60).collect());
        }
        if self.down > 0 {
            let mut names = self.down_names[..self.down_names.len().min(NAMES_SHOWN)].join(", ");
            if self.down_names.len() > NAMES_SHOWN {
                names += &format!(" +{} more", self.down_names.len() - NAMES_SHOWN);
            }
            return (format!("{} service{} down", self.down, crate::text::plural(self.down as usize)), names);
        }
        let pending = if self.pending > 0 { format!(" · {} pending", self.pending) } else { String::new() };
        (format!("all {} services up", self.up), format!("homelab healthy{pending}"))
    }

    fn read(rows: &str) -> Self {
        let mut fleet = Self::default();
        for row in rows.lines() {
            match row.split('\t').collect::<Vec<_>>()[..] {
                ["1", status, count, ..] => fleet.count(status, count.parse().unwrap_or(0)),
                ["2", name, ..] if !name.trim().is_empty() => fleet.down_names.push(name.trim().to_string()),
                _ => {}
            }
        }
        if fleet.up + fleet.down + fleet.pending + fleet.maintenance == 0 {
            fleet.error = "no monitors returned".to_string();
        }
        fleet
    }

    fn count(&mut self, status: &str, count: u64) {
        match status {
            "0" => self.down = count,
            "1" => self.up = count,
            "2" => self.pending = count,
            "3" => self.maintenance = count,
            _ => {}
        }
    }
}

pub fn poll(settings: &Settings) -> Fleet {
    if settings.host.is_empty() || settings.container.is_empty() {
        return Fleet::failed("homelab not configured (fleet.env)");
    }
    let (container, database) = (&settings.container, &settings.database);
    let remote = format!("pct exec {container} -- sqlite3 -separator \"\t\" \"{database}\" \"{QUERY}\"");
    let mut ssh = Command::new("ssh");
    ssh.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", &settings.host, &remote]);
    match process::output(&mut ssh, LIMIT) {
        Err(error) => Fleet::failed(format!("kuma unreachable ({error})")),
        Ok(output) if !output.status.success() => {
            let complaint = String::from_utf8_lossy(&output.stderr);
            Fleet::failed(
                complaint.trim().lines().last().unwrap_or("query failed").chars().take(80).collect::<String>(),
            )
        }
        Ok(output) => Fleet::read(&String::from_utf8_lossy(&output.stdout)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_healthy_fleet_is_counted() {
        let fleet = Fleet::read("1\t1\t88\n1\t2\t1\n");
        assert!(fleet.healthy());
        let expected = ("all 88 services up".to_string(), "homelab healthy · 1 pending".to_string());
        assert_eq!(fleet.summary(), expected);
    }

    #[test]
    fn services_that_are_down_are_named() {
        let fleet = Fleet::read("1\t1\t80\n1\t0\t5\n2\tA\t0\n2\tB\t0\n2\tC\t0\n2\tD\t0\n2\tE\t0\n");
        assert!(!fleet.healthy());
        assert_eq!(fleet.summary(), ("5 services down".to_string(), "A, B, C, D +1 more".to_string()));
        assert_eq!(Fleet::read("1\t0\t1\n2\tA\t0").summary().0, "1 service down");
    }

    #[test]
    fn a_failure_is_shown_as_one() {
        assert_eq!(Fleet::read("").summary().1, "no monitors returned");
        assert!(!Fleet::failed("x").healthy());
    }
}
