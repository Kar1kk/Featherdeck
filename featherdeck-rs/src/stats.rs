//! Statystyki komputera: CPU, RAM, GPU (liczniki jądra grafiki), sieć. Próbkowane tylko wtedy, gdy karta jest rozwinięta.

use crate::lang::tr;
use std::time::Instant;
use windows::{
    Wdk::Graphics::Direct3D::*, Win32::Foundation::*, Win32::NetworkManagement::IpHelper::*,
    Win32::System::SystemInformation::*, Win32::System::Threading::GetSystemTimes,
};

#[derive(Default)]
pub struct Stats {
    pub cpu: Option<f32>, // procent; None do drugiej próbki
    pub ram: f32,         // procent
    pub gpu: Option<f32>,
    pub down: Option<f64>, // bajty/s
    pub up: Option<f64>,
    prev_cpu: Option<(u64, u64)>,
    prev_net: Option<(u64, u64, Instant)>,
    prev_gpu: Option<(Vec<i64>, Instant)>,
}

impl Stats {
    pub fn sample(&mut self) {
        unsafe {
            let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
                let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
                // Czas jądra zawiera też bezczynność.
                let (idle, total) = (ft(idle), ft(kernel) + ft(user));
                if let Some((pi, pt)) = self.prev_cpu {
                    self.cpu = Some(busy_pct(idle - pi, total - pt));
                }
                self.prev_cpu = Some((idle, total));
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                self.ram = m.dwMemoryLoad as f32;
            }
        }
        if let Some((rx, tx)) = net_bytes() {
            let now = Instant::now();
            if let Some((prx, ptx, t)) = self.prev_net {
                let s = (now - t).as_secs_f64().max(0.001);
                self.down = Some(rx.saturating_sub(prx) as f64 / s);
                self.up = Some(tx.saturating_sub(ptx) as f64 / s);
            }
            self.prev_net = Some((rx, tx, now));
        }
        if let Some(times) = gpu_times() {
            let now = Instant::now();
            if let Some((prev, t)) = &self.prev_gpu {
                self.gpu = gpu_pct(prev, &times, (now - *t).as_secs_f64());
            }
            self.prev_gpu = Some((times, now));
        }
    }

    /// Po przerwie (karta zwinięta) pierwsza próbka liczyłaby średnią z całej przerwy.
    pub fn reset(&mut self) {
        (self.prev_cpu, self.prev_net, self.prev_gpu) = (None, None, None);
        (self.cpu, self.gpu, self.down, self.up) = (None, None, None, None);
    }
}

fn busy_pct(idle: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (100.0 * (1.0 - idle as f64 / total as f64)).clamp(0.0, 100.0) as f32 }
}

/// Suma bajtów fizycznych kart sieciowych, także rozłączonych: licznik karty trwa od startu komputera i po jej włączeniu
/// doszedłby cały naraz (bez pętli zwrotnej, tuneli i sterowników filtrujących, które dublują ruch).
fn net_bytes() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().ok()?;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let (mut rx, mut tx) = (0, 0);
        for r in rows {
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            let hardware = flags & 1 != 0;
            let filter = flags & 2 != 0;
            if hardware && !filter {
                rx += r.InOctets;
                tx += r.OutOctets;
            }
        }
        FreeMibTable(table as *const _);
        Some((rx, tx))
    }
}

pub fn speed(bps: f64) -> String {
    if bps >= 1_048_576.0 {
        format!("{:.1} MB/s", bps / 1_048_576.0).replace('.', tr(",", "."))
    } else if bps >= 1024.0 {
        format!("{:.0} kB/s", bps / 1024.0)
    } else {
        format!("{bps:.0} B/s")
    }
}

/// Czas pracy każdego silnika (węzła) każdej karty graficznej w jednostkach 100 ns – to samo źródło co
/// Menedżer zadań. NVML dawałby to samo, ale ładuje do procesu ok. 20 MB, których nie oddaje.
fn gpu_times() -> Option<Vec<i64>> {
    unsafe {
        let mut e = D3DKMT_ENUMADAPTERS2::default();
        D3DKMTEnumAdapters2(&mut e).ok().ok()?;
        let mut adapters = vec![D3DKMT_ADAPTERINFO::default(); e.NumAdapters as usize];
        e.pAdapters = adapters.as_mut_ptr();
        D3DKMTEnumAdapters2(&mut e).ok().ok()?;
        adapters.truncate(e.NumAdapters as usize);
        let mut times = Vec::new();
        for a in &adapters {
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: a.hAdapter });
            let mut q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_ADAPTER, AdapterLuid: a.AdapterLuid, ..Default::default() };
            if D3DKMTQueryStatistics(&q).is_err() {
                continue;
            }
            let nodes = q.QueryResult.AdapterInformation.NodeCount;
            for node in 0..nodes {
                q = D3DKMT_QUERYSTATISTICS { Type: D3DKMT_QUERYSTATISTICS_NODE, AdapterLuid: a.AdapterLuid, ..Default::default() };
                q.Anonymous.QueryNode.NodeId = node;
                let t = if D3DKMTQueryStatistics(&q).is_ok() { q.QueryResult.NodeInformation.GlobalInformation.RunningTime } else { 0 };
                times.push(t);
            }
        }
        Some(times)
    }
}

/// Obciążenie najbardziej zajętego silnika, jak w Menedżerze zadań.
fn gpu_pct(prev: &[i64], now: &[i64], secs: f64) -> Option<f32> {
    if prev.len() != now.len() || now.is_empty() || secs <= 0.0 {
        return None; // zmieniła się lista kart – poczekaj na kolejną próbkę
    }
    let busiest = prev.iter().zip(now).map(|(p, n)| (n - p).max(0)).max()?;
    Some((busiest as f64 / (secs * 1e7) * 100.0).clamp(0.0, 100.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procent_cpu_i_predkosc() {
        assert_eq!(busy_pct(25, 100), 75.0);
        assert_eq!(busy_pct(0, 0), 0.0);
        assert_eq!(speed(1_572_864.0), "1,5 MB/s");
        assert_eq!(speed(2048.0), "2 kB/s");
        assert_eq!(gpu_pct(&[0, 100], &[5_000_000, 200], 1.0), Some(50.0));
        assert_eq!(gpu_pct(&[0], &[1, 2], 1.0), None);
    }

    #[test]
    fn probkowanie_dziala() {
        let mut s = Stats::default();
        s.sample();
        std::thread::sleep(std::time::Duration::from_millis(50));
        s.sample();
        assert!(s.cpu.is_some() && s.ram > 0.0 && s.down.is_some() && s.gpu.is_some());
    }
}
