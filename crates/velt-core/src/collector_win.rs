// Windows-only SystemCollector and NT/PDH helpers, included at crate root on Windows.

fn win32_error(error: windows::core::Error) -> CoreError {
    let code = error.code().0 as u32 & 0xffff;
    match code {
        code if code == ERROR_ACCESS_DENIED.0 => CoreError::AccessDenied,
        code if code == ERROR_INVALID_PARAMETER.0 || code == ERROR_NOT_FOUND.0 => {
            CoreError::NotFound
        }
        code => CoreError::Win32(code),
    }
}

#[derive(Clone, Copy)]
struct ProcessCounters {
    create_time: i64,
    kernel_time: u64,
    user_time: u64,
    read_bytes: u64,
    write_bytes: u64,
}

fn retry_due(deadline: Option<&u64>, now: u64) -> bool {
    deadline.is_none_or(|until| *until <= now)
}

impl ProcessCounters {
    fn continuous_with(&self, previous: Option<&Self>) -> bool {
        previous.is_some_and(|prev| prev.create_time == self.create_time)
    }

    fn rates(
        &self,
        previous: Option<&Self>,
        elapsed_secs: f64,
        logical_cpus: u32,
    ) -> (f32, f32, f32, u64) {
        let Some(previous) = previous.filter(|p| p.create_time == self.create_time) else {
            return (0.0, 0.0, 0.0, 0);
        };
        if !elapsed_secs.is_finite() || elapsed_secs < MIN_RATE_DT_SECS {
            return (0.0, 0.0, 0.0, 0);
        }
        let denom = elapsed_secs * 100_000.0 * logical_cpus as f64;
        let kernel_delta = self.kernel_time.saturating_sub(previous.kernel_time);
        let user_delta = self.user_time.saturating_sub(previous.user_time);
        let kernel_pct = (kernel_delta as f64 / denom).clamp(0.0, 100.0) as f32;
        let user_pct = (user_delta as f64 / denom).clamp(0.0, 100.0) as f32;
        let cpu_pct =
            ((kernel_delta.saturating_add(user_delta)) as f64 / denom).clamp(0.0, 100.0) as f32;
        let io_bytes = self.read_bytes.saturating_sub(previous.read_bytes) as u128
            + self.write_bytes.saturating_sub(previous.write_bytes) as u128;
        (
            cpu_pct,
            kernel_pct,
            user_pct,
            (io_bytes as f64 / elapsed_secs) as u64,
        )
    }
}

#[derive(Clone, Default)]
struct CachedGpuSummary {
    utilization_percent: f32,
    dedicated_vram_used_bytes: u64,
    shared_vram_used_bytes: u64,
    adapters: Vec<GpuAdapterSample>,
    npus: Vec<NpuAdapterSample>,
}

pub(crate) fn disk_active_available(disks: &[DiskSample]) -> bool {
    disks.iter().any(|d| d.active_available)
}

#[allow(clippy::type_complexity)]
fn resolve_gpu_summary(
    last_valid_gpu: &mut Option<CachedGpuSummary>,
    gpu_sample: gpu::GpuSample,
) -> (
    f32,
    u64,
    u64,
    Vec<GpuAdapterSample>,
    Vec<GpuProcessEngine>,
    Vec<NpuAdapterSample>,
) {
    if !gpu_sample.pending {
        *last_valid_gpu = Some(CachedGpuSummary {
            utilization_percent: gpu_sample.utilization_percent,
            dedicated_vram_used_bytes: gpu_sample.dedicated_vram_used_bytes,
            shared_vram_used_bytes: gpu_sample.shared_vram_used_bytes,
            adapters: gpu_sample.adapters.clone(),
            npus: gpu_sample.npus.clone(),
        });
        (
            gpu_sample.utilization_percent,
            gpu_sample.dedicated_vram_used_bytes,
            gpu_sample.shared_vram_used_bytes,
            gpu_sample.adapters,
            gpu_sample.process_engines,
            gpu_sample.npus,
        )
    } else if let Some(cached) = last_valid_gpu.as_ref() {
        // Keep adapter-level summary across pending ticks, but never carry stale
        // per-PID engine rows that could be misattributed on PID reuse.
        (
            cached.utilization_percent,
            cached.dedicated_vram_used_bytes,
            cached.shared_vram_used_bytes,
            cached.adapters.clone(),
            Vec::new(),
            cached.npus.clone(),
        )
    } else {
        (0.0, 0, 0, Vec::new(), Vec::new(), Vec::new())
    }
}

/// Stateful system telemetry collector that reuses its NT/IP Helper scratch buffers across ticks.
pub struct SystemCollector {
    buffer: Vec<u8>,
    port_buffer: Vec<u8>,
    previous: HashMap<u32, ProcessCounters>,
    current: HashMap<u32, ProcessCounters>,
    meta_cache: HashMap<(u32, i64), process::ProcessMeta>,
    desc_cache: HashMap<Arc<str>, Arc<str>>,
    sid_cache: HashMap<Vec<u8>, Arc<str>>,
    user_cache: HashSet<Arc<str>>,
    cmd_cache: HashMap<(u32, i64), Arc<str>>,
    retry_meta: HashMap<(u32, i64), u64>,
    retry_cmd: HashMap<(u32, i64), u64>,
    ver_cache: HashMap<Arc<str>, Arc<str>>,
    empty_str: Arc<str>,
    extra_cols_mask: u32,
    last_sample: Option<Instant>,
    last_net_sample: Option<Instant>,
    last_etw_sample: Option<Instant>,
    last_net_tracker_sample: Option<Instant>,
    logical_cpus: u32,
    cpu_name: String,
    cpu_mhz: u32,
    previous_cores: Vec<nt::CorePerfCounters>,
    cpu: Option<cpu::CpuCollector>,
    cpu_use_utility: bool,
    disk: Option<disk::DiskCollector>,
    disk_catalog: Option<Arc<DiskCatalog>>,
    last_disk_catalog_probe: Option<Instant>,
    gpu: Option<gpu::GpuCollector>,
    last_valid_gpu: Option<CachedGpuSummary>,
    previous_net_adapters: HashMap<u64, net::NetworkCounters>,
    selected_net_adapter: Option<u64>,
    net_tracker: net::ProcessNetTracker,
    etw: Option<etw::EtwCollector>,
    last_etw_disk_valid: bool,
    telemetry_ready: bool,
    stop_flag: Arc<AtomicBool>,
}

impl SystemCollector {
    pub fn new() -> Result<Self, CoreError> {
        let mut collector = Self::new_fast()?;
        collector.init_telemetry();
        Ok(collector)
    }

    pub fn new_fast() -> Result<Self, CoreError> {
        // SAFETY: ALL_PROCESSOR_GROUPS requests the system-wide active processor count.
        let logical_cpus = unsafe {
            windows::Win32::System::Threading::GetActiveProcessorCount(
                windows::Win32::System::Threading::ALL_PROCESSOR_GROUPS,
            )
        }
        .max(1);
        let (cpu_name, cpu_mhz) = cpu::read_info();
        Ok(Self {
            buffer: vec![0; 64 * 1024],
            port_buffer: Vec::new(),
            previous: HashMap::new(),
            current: HashMap::new(),
            meta_cache: HashMap::new(),
            desc_cache: HashMap::new(),
            sid_cache: HashMap::new(),
            user_cache: HashSet::new(),
            cmd_cache: HashMap::new(),
            retry_meta: HashMap::new(),
            retry_cmd: HashMap::new(),
            ver_cache: HashMap::new(),
            empty_str: Arc::from(""),
            extra_cols_mask: 0,
            last_sample: None,
            last_net_sample: None,
            last_etw_sample: None,
            last_net_tracker_sample: None,
            logical_cpus,
            cpu_name,
            cpu_mhz,
            previous_cores: Vec::new(),
            cpu: None,
            cpu_use_utility: false,
            disk: None,
            disk_catalog: None,
            last_disk_catalog_probe: None,
            gpu: None,
            last_valid_gpu: None,
            previous_net_adapters: HashMap::new(),
            selected_net_adapter: None,
            net_tracker: net::ProcessNetTracker::default(),
            etw: None,
            last_etw_disk_valid: false,
            telemetry_ready: false,
            stop_flag: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Requests cooperative shutdown only; no native call is force-cancelled.
    pub fn set_stop_flag(&mut self, flag: Arc<AtomicBool>) {
        self.stop_flag = flag;
    }

    fn checkpoint(&self) -> Result<(), CoreError> {
        Self::check_stop(&self.stop_flag)
    }

    fn check_stop(flag: &AtomicBool) -> Result<(), CoreError> {
        if flag.load(Ordering::Acquire) {
            return Err(CoreError::Win32(
                windows::Win32::Foundation::ERROR_CANCELLED.0,
            ));
        }
        Ok(())
    }

    pub fn init_telemetry(&mut self) {
        if self.telemetry_ready || self.checkpoint().is_err() {
            return;
        }
        let mut cpu = cpu::CpuCollector::new();
        cpu.set_use_utility(self.cpu_use_utility);
        self.cpu = Some(cpu);
        if self.checkpoint().is_err() {
            return;
        }
        self.disk = Some(disk::DiskCollector::new());
        if self.checkpoint().is_err() {
            return;
        }
        self.disk_catalog = Some(Arc::new(disk_info::probe_disk_catalog()));
        self.last_disk_catalog_probe = Some(Instant::now());
        if self.checkpoint().is_err() {
            return;
        }
        self.gpu = Some(gpu::GpuCollector::new());
        if self.checkpoint().is_err() {
            return;
        }
        self.etw = etw::EtwCollector::try_start();
        self.telemetry_ready = true;
    }

    pub fn set_net_adapter(&mut self, luid: Option<u64>) {
        self.selected_net_adapter = luid;
    }

    pub fn set_cpu_use_utility(&mut self, use_utility: bool) {
        self.cpu_use_utility = use_utility;
        if let Some(cpu) = &mut self.cpu {
            cpu.set_use_utility(use_utility);
        }
    }

    pub fn set_extra_cols_mask(&mut self, mask: u32) {
        let masked = mask & EXTRA_COL_ALL_MASK;
        if (masked & EXTRA_COL_COMMAND_LINE) == 0 {
            self.cmd_cache.clear();
            self.retry_cmd.clear();
        }
        if (masked & EXTRA_COL_FILE_VERSION) == 0 && !self.ver_cache.is_empty() {
            self.ver_cache.clear();
            self.ver_cache.shrink_to_fit();
        }
        self.extra_cols_mask = masked;
    }

    pub fn collect_fast_initial(&mut self) -> Result<SystemSnapshot, CoreError> {
        self.checkpoint()?;
        let length = nt::query_processes(&mut self.buffer)?;
        let sampled_at = Instant::now();
        // SAFETY: GetTickCount64 has no pointer arguments or preconditions.
        let timestamp_ms = unsafe { GetTickCount64() };
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: memory is initialized and dwLength matches its layout.
        unsafe { GlobalMemoryStatusEx(&mut memory) }.map_err(win32_error)?;
        let records = nt::parse_processes(&self.buffer[..length])?;
        nt::shrink_process_buffer(&mut self.buffer, length);

        let overview = memory::query_memory_overview();
        let mut summary = SystemSummary {
            memory_used_bytes: memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys),
            memory_total_bytes: memory.ullTotalPhys,
            memory_committed_bytes: overview.commit_total_bytes,
            memory_commit_limit_bytes: overview.commit_limit_bytes,
            process_count: records.len() as u32,
            logical_cpus: self.logical_cpus,
            cpu_name: self.cpu_name.clone(),
            cpu_mhz: self.cpu_mhz,
            uptime_secs: timestamp_ms / 1000,
            telemetry_pending: true,
            ..Default::default()
        };
        self.current.clear();
        self.checkpoint()?;
        let mut window_info = process::collect_window_info();
        let mut processes = Vec::with_capacity(records.len());
        for (mut process, counters) in records {
            self.checkpoint()?;
            if process.pid > 4 {
                process.has_visible_window = window_info.visible_pids.contains(&process.pid);
                if let Some((title, hung)) = window_info.titles.remove(&process.pid) {
                    process.window_title = title;
                    process.is_hung = hung;
                }
                process.arch = "x64".to_owned();
                process.integrity = crate::i18n::strings().core.integrity_medium.to_owned();
            } else {
                process.semantic_tag = semantic::classify_semantic_tag(&process.name, None, None);
                process.user = "SYSTEM".into();
                process.arch = "x64".to_owned();
                process.integrity = crate::i18n::strings().core.integrity_system.to_owned();
            }
            process.category = classify_process_category(
                process.pid,
                &process.name,
                &process.exe_path,
                process.has_visible_window,
            );
            summary.thread_count = summary.thread_count.saturating_add(process.threads);
            summary.handle_count = summary.handle_count.saturating_add(process.handles);
            if process.pid == std::process::id() {
                summary.self_private_bytes = process.private_working_set;
            }
            self.current.insert(process.pid, counters);
            process.name.shrink_to_fit();
            process.window_title.shrink_to_fit();
            processes.push(process);
        }
        webview::resolve_webview_hosts(&mut processes);
        let (compressed_bytes, compression_status) = collect_memory_compression(&processes);
        summary.memory_compressed_bytes = compressed_bytes;
        summary.memory_compression_status = compression_status;
        std::mem::swap(&mut self.previous, &mut self.current);
        self.last_sample = Some(sampled_at);
        Ok(SystemSnapshot {
            timestamp_ms,
            summary,
            processes,
            ports: Vec::new(),
        })
    }

    pub fn collect(&mut self) -> Result<SystemSnapshot, CoreError> {
        self.collect_with_options(true, None, ports::collect)
    }

    pub fn collect_with_ports(&mut self, include_ports: bool) -> Result<SystemSnapshot, CoreError> {
        self.collect_with_options(include_ports, None, ports::collect)
    }

    pub fn collect_with_ports_batched(
        &mut self,
        include_ports: bool,
        meta_batch_limit: Option<usize>,
    ) -> Result<SystemSnapshot, CoreError> {
        self.collect_with_options(include_ports, meta_batch_limit, ports::collect)
    }

    fn collect_with_options(
        &mut self,
        include_ports: bool,
        meta_batch_limit: Option<usize>,
        collect_ports: impl FnOnce(
            &mut Vec<u8>,
            &[ProcessSample],
        ) -> Result<Vec<ListeningPort>, CoreError>,
    ) -> Result<SystemSnapshot, CoreError> {
        self.init_telemetry();
        self.checkpoint()?;
        if !include_ports {
            self.port_buffer = Vec::new();
        }
        let length = nt::query_processes(&mut self.buffer)?;
        let sampled_at = Instant::now();
        // SAFETY: GetTickCount64 has no pointer arguments or preconditions.
        let timestamp_ms = unsafe { GetTickCount64() };
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: memory is initialized and dwLength matches its layout.
        unsafe { GlobalMemoryStatusEx(&mut memory) }.map_err(win32_error)?;
        let collect_ctx_switches = (self.extra_cols_mask & EXTRA_COL_CONTEXT_SWITCHES) != 0;
        let records =
            nt::parse_processes_with_options(&self.buffer[..length], collect_ctx_switches)?;
        nt::shrink_process_buffer(&mut self.buffer, length);
        let elapsed_secs = self
            .last_sample
            .map_or(0.0, |last| sampled_at.duration_since(last).as_secs_f64());
        self.checkpoint()?;
        let (raw_adapters, network_status) = collect_optional(true, net::collect_adapters);
        let net_sampled_at = Instant::now();
        let net_elapsed_secs = self.last_net_sample.map_or(0.0, |last| {
            net_sampled_at.duration_since(last).as_secs_f64()
        });
        self.last_net_sample = Some(net_sampled_at);
        let AdapterFrame {
            net_adapters,
            next_net_adapters,
            net_pending_luids,
        } = sample_network(raw_adapters, &self.previous_net_adapters, net_elapsed_secs);
        let (net_rx_bytes_per_sec, net_tx_bytes_per_sec, net_adapter_name, net_link_speed_bps) =
            select_network_summary(&net_adapters, self.selected_net_adapter);
        self.checkpoint()?;
        let curr_cores = nt::query_core_counters(self.logical_cpus);
        let fallback_cpu = nt::compute_total_cpu(&self.previous_cores, &curr_cores);
        let per_core_cpu = fallback_cpu
            .map(|_| nt::compute_per_core_cpu(&self.previous_cores, &curr_cores))
            .unwrap_or_default();
        self.previous_cores = curr_cores;
        let cpu_sample = self.cpu.as_mut().map_or_else(
            || CpuSample {
                percent: fallback_cpu,
                time_percent: fallback_cpu,
                live_mhz: self.cpu_mhz,
                cpu_mhz_is_live: false,
                source: if fallback_cpu.is_some() {
                    CpuSource::NtFallback
                } else {
                    CpuSource::Pending
                },
            },
            |c| c.sample(self.cpu_mhz, fallback_cpu),
        );
        let refresh_catalog = self
            .last_disk_catalog_probe
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(60));
        if refresh_catalog {
            self.disk_catalog = Some(Arc::new(disk_info::probe_disk_catalog()));
            self.last_disk_catalog_probe = Some(Instant::now());
        }
        let disk_catalog_ref = self.disk_catalog.as_deref();
        let (disk_active_percent, disk_max_active_percent, disks) = self
            .disk
            .as_mut()
            .map_or((0.0, 0.0, Vec::new()), |d| d.sample_disks(disk_catalog_ref));
        let disk_total_bytes_per_sec = disks.iter().fold(0_u64, |acc, d| {
            acc.saturating_add(d.read_bytes_per_sec.saturating_add(d.write_bytes_per_sec))
        });
        let need_dedicated = self.extra_cols_mask & EXTRA_COL_GPU_DEDICATED != 0;
        let need_shared = self.extra_cols_mask & EXTRA_COL_GPU_SHARED != 0;
        self.checkpoint()?;
        let mut gpu_sample = self.gpu.as_mut().map_or_else(Default::default, |g| {
            g.sample_with_pid_vram(need_dedicated, need_shared)
        });
        let gpu_pending = gpu_sample.pending;
        let gpu_per_pid = if gpu_pending {
            HashMap::new()
        } else {
            std::mem::take(&mut gpu_sample.per_pid)
        };
        let gpu_per_pid_dedicated = if gpu_pending {
            HashMap::new()
        } else {
            std::mem::take(&mut gpu_sample.per_pid_dedicated)
        };
        let gpu_per_pid_shared = if gpu_pending {
            HashMap::new()
        } else {
            std::mem::take(&mut gpu_sample.per_pid_shared)
        };
        let (
            gpu_utilization_percent,
            gpu_vram_used_bytes,
            gpu_shared_vram_used_bytes,
            gpus,
            gpu_process_engines,
            npus,
        ) = resolve_gpu_summary(&mut self.last_valid_gpu, gpu_sample);
        self.checkpoint()?;
        let etw_rates = self.etw.as_ref().filter(|e| e.is_active()).map(|e| {
            let etw_sampled_at = Instant::now();
            let etw_elapsed_secs = self.last_etw_sample.map_or(0.0, |last| {
                etw_sampled_at.duration_since(last).as_secs_f64()
            });
            self.last_etw_sample = Some(etw_sampled_at);
            e.take_rates(etw_elapsed_secs)
        });
        self.last_etw_disk_valid = etw_rates.as_ref().is_some_and(|r| r.disk_valid);
        let etw_net_valid = etw_rates.as_ref().is_some_and(|r| r.net_valid);
        let net_per_pid = step_process_net_fallback(
            etw_net_valid,
            &mut self.net_tracker,
            &mut self.last_net_tracker_sample,
            Instant::now(),
            net::ProcessNetTracker::sample,
        );
        let overview = memory::query_memory_overview();
        let process_net_access_denied = net_per_pid.as_ref().is_some_and(|s| s.access_denied);
        let process_net_pending = net_per_pid.as_ref().is_some_and(|s| s.pending);
        let mut summary = SystemSummary {
            cpu_pending: cpu_sample.percent.is_none(),
            cpu_source: cpu_sample.source,
            gpu_pending,
            total_cpu_percent: cpu_sample.percent.unwrap_or_default(),
            cpu_time_percent: cpu_sample.time_percent,
            network_status,
            net_pending_luids,
            process_net_access_denied,
            process_net_pending,
            disk_active_available: disk_active_available(&disks),
            disk_throughput_available: !disks.is_empty()
                && disks.iter().all(|d| d.throughput_available),
            memory_used_bytes: memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys),
            memory_total_bytes: memory.ullTotalPhys,
            memory_committed_bytes: overview.commit_total_bytes,
            memory_commit_limit_bytes: overview.commit_limit_bytes,
            disk_active_percent,
            disk_max_active_percent,
            disk_total_bytes_per_sec,
            disks,
            disk_catalog: self.disk_catalog.clone(),
            net_rx_bytes_per_sec,
            net_tx_bytes_per_sec,
            cpu_name: self.cpu_name.clone(),
            cpu_mhz: cpu_sample.live_mhz,
            cpu_mhz_is_live: cpu_sample.cpu_mhz_is_live,
            net_adapter_name,
            net_adapters,
            active_net_adapter_luid: self.selected_net_adapter,
            net_link_speed_bps,
            process_count: records.len() as u32,
            logical_cpus: self.logical_cpus,
            per_core_cpu,
            gpu_name: self
                .gpu
                .as_ref()
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            gpu_vram_total_bytes: self.gpu.as_ref().map_or(0, |g| g.dedicated_vram_bytes),
            gpu_vram_used_bytes,
            gpu_shared_vram_used_bytes,
            gpu_utilization_percent,
            gpus,
            gpu_process_engines,
            npus,
            uptime_secs: timestamp_ms / 1000,
            ..Default::default()
        };
        self.current.clear();
        Self::check_stop(&self.stop_flag)?;
        let mut window_info = process::collect_window_info();
        let mut meta_enriched = 0usize;
        let mut processes = Vec::with_capacity(records.len());
        for (mut process, counters) in records {
            Self::check_stop(&self.stop_flag)?;
            let (cpu, kernel_pct, user_pct, disk) = counters.rates(
                self.previous.get(&process.pid),
                elapsed_secs,
                self.logical_cpus,
            );
            // PID 0 accounts for idle time, not CPU usage.
            if process.pid == 0 {
                process.cpu_percent = 0.0;
                process.kernel_percent = 0.0;
                process.user_percent = 0.0;
            } else {
                process.cpu_percent = cpu;
                process.kernel_percent = kernel_pct;
                process.user_percent = user_pct;
            }
            let continuous = counters.continuous_with(self.previous.get(&process.pid));
            if continuous {
                process.disk_bytes_per_sec = etw_rates
                    .as_ref()
                    .map_or(disk, |r| r.disk_rate(process.pid, disk));
                let fallback_net = net_per_pid
                    .as_ref()
                    .and_then(|s| s.rates.get(&process.pid).copied())
                    .unwrap_or(0);
                process.net_bps = etw_rates
                    .as_ref()
                    .map_or(fallback_net, |r| r.net_rate(process.pid, fallback_net));
                process.gpu_percent = gpu_per_pid.get(&process.pid).copied().unwrap_or(0.0);
                if need_dedicated || need_shared {
                    process.gpu_dedicated_bytes = gpu_per_pid_dedicated
                        .get(&process.pid)
                        .copied()
                        .unwrap_or(0);
                    process.gpu_shared_bytes =
                        gpu_per_pid_shared.get(&process.pid).copied().unwrap_or(0);
                }
            } else {
                summary.pid_rates_pending.push(ProcessKey::from(&process));
                process.net_bps = 0;
                process.disk_bytes_per_sec = 0;
                process.gpu_percent = 0.0;
                process.gpu_dedicated_bytes = 0;
                process.gpu_shared_bytes = 0;
            }

            if process.pid > 4 {
                let key = (process.pid, process.create_time);
                if !self.meta_cache.contains_key(&key)
                    && retry_due(self.retry_meta.get(&key), timestamp_ms)
                    && meta_batch_limit.is_none_or(|limit| meta_enriched < limit)
                {
                    let meta = process::query_process_meta(
                        process.pid,
                        Some(process.create_time),
                        &mut self.desc_cache,
                        &mut self.sid_cache,
                        &mut self.user_cache,
                    );
                    meta_enriched += 1;
                    if !meta.exe_path.is_empty() {
                        self.meta_cache.insert(key, meta);
                        self.retry_meta.remove(&key);
                    } else {
                        self.retry_meta
                            .insert(key, timestamp_ms.saturating_add(5_000));
                        process.user = meta.user;
                    }
                }
                if let Some(meta) = self.meta_cache.get(&key) {
                    process.exe_path = meta.exe_path.clone();
                    process.file_description = meta.file_description.clone();
                    process.subprocess_role = meta.subprocess_role;
                    process.semantic_tag = meta.semantic_tag.clone();
                    process.user = meta.user.clone();
                    process.arch = meta.arch.clone();
                    process.integrity = meta.integrity.clone();
                    process.is_efficiency_mode =
                        process::query_efficiency_mode(process.pid, Some(process.create_time));
                } else {
                    process.arch = "x64".to_owned();
                    process.integrity = crate::i18n::strings().core.integrity_medium.to_owned();
                }
                if (self.extra_cols_mask & EXTRA_COL_COMMAND_LINE) != 0 {
                    if !self.cmd_cache.contains_key(&key)
                        && retry_due(self.retry_cmd.get(&key), timestamp_ms)
                    {
                        match process::query_process_command_line(process.pid, process.create_time)
                        {
                            Ok(command) => {
                                self.cmd_cache.insert(key, Arc::from(command));
                                self.retry_cmd.remove(&key);
                            }
                            Err(_) => {
                                self.retry_cmd
                                    .insert(key, timestamp_ms.saturating_add(5_000));
                            }
                        }
                    }
                    process.command_line =
                        Arc::clone(self.cmd_cache.get(&key).unwrap_or(&self.empty_str));
                } else {
                    process.command_line = Arc::clone(&self.empty_str);
                }
                if (self.extra_cols_mask & EXTRA_COL_FILE_VERSION) != 0
                    && !process.exe_path.is_empty()
                {
                    let ver = if let Some(cached) = self.ver_cache.get(&process.exe_path) {
                        Arc::clone(cached)
                    } else {
                        let v: Arc<str> =
                            Arc::from(process::query_file_version(&process.exe_path).as_str());
                        if self.ver_cache.len() < 1024 {
                            self.ver_cache
                                .insert(Arc::clone(&process.exe_path), Arc::clone(&v));
                        }
                        v
                    };
                    process.file_version = ver;
                } else {
                    process.file_version = Arc::clone(&self.empty_str);
                }
                if continuous {
                    process.has_visible_window = window_info.visible_pids.contains(&process.pid);
                    if let Some((title, hung)) = window_info.titles.remove(&process.pid) {
                        process.window_title = title;
                        process.is_hung = hung;
                    }
                }
            } else {
                process.semantic_tag = semantic::classify_semantic_tag(&process.name, None, None);
                process.user = "SYSTEM".into();
                process.arch = "x64".to_owned();
                process.integrity = crate::i18n::strings().core.integrity_system.to_owned();
            }
            process.category = classify_process_category(
                process.pid,
                &process.name,
                &process.exe_path,
                process.has_visible_window,
            );

            summary.thread_count = summary.thread_count.saturating_add(process.threads);
            summary.handle_count = summary.handle_count.saturating_add(process.handles);
            if process.pid == std::process::id() {
                summary.self_private_bytes = process.private_working_set;
            }
            self.current.insert(process.pid, counters);
            process.name.shrink_to_fit();
            process.window_title.shrink_to_fit();
            processes.push(process);
        }
        let meta_cache = &self.meta_cache;
        webview::resolve_webview_hosts_with_cmdlines(&mut processes, |pid, created| {
            meta_cache
                .get(&(pid, created))
                .map(|m| m.webview_cmdline.as_ref())
        });
        let (compressed_bytes, compression_status) = collect_memory_compression(&processes);
        summary.memory_compressed_bytes = compressed_bytes;
        summary.memory_compression_status = compression_status;
        summary.gpu_process_engines.retain(|engine| {
            self.current
                .get(&engine.pid)
                .is_some_and(|curr| curr.continuous_with(self.previous.get(&engine.pid)))
        });
        let live = |&(pid, created): &(u32, i64), _: &mut u64| {
            self.current
                .get(&pid)
                .is_some_and(|p| p.create_time == created)
        };
        self.retry_meta.retain(live);
        self.retry_cmd.retain(live);
        self.meta_cache.retain(|&(pid, created), _| {
            self.current
                .get(&pid)
                .is_some_and(|p| p.create_time == created)
        });
        if !self.cmd_cache.is_empty() {
            self.cmd_cache.retain(|&(pid, created), _| {
                self.current
                    .get(&pid)
                    .is_some_and(|p| p.create_time == created)
            });
        }
        let live_paths: HashSet<&str> = processes
            .iter()
            .filter(|p| !p.exe_path.is_empty())
            .map(|p| p.exe_path.as_ref())
            .collect();
        let live_users: HashSet<&str> = processes
            .iter()
            .filter(|p| !p.user.is_empty())
            .map(|p| p.user.as_ref())
            .collect();
        self.desc_cache
            .retain(|path, _| live_paths.contains(path.as_ref()));
        if !self.ver_cache.is_empty() {
            self.ver_cache
                .retain(|path, _| live_paths.contains(path.as_ref()));
        }
        self.sid_cache
            .retain(|_, user| live_users.contains(user.as_ref()));
        self.user_cache
            .retain(|user| live_users.contains(user.as_ref()));
        self.checkpoint()?;
        let (ports, status) = collect_optional(include_ports, || {
            collect_ports(&mut self.port_buffer, &processes)
        });
        summary.port_status = status;
        std::mem::swap(&mut self.previous, &mut self.current);
        self.last_sample = Some(sampled_at);
        self.previous_net_adapters = next_net_adapters;
        Ok(SystemSnapshot {
            timestamp_ms,
            summary,
            processes,
            ports,
        })
    }
}

fn collect_memory_compression(
    processes: &[ProcessSample],
) -> (Option<u64>, MemoryCompressionStatus) {
    const STATUS_PRIVILEGE_NOT_HELD: i32 = 0xc0000061_u32 as i32;
    let store_res = nt::query_memory_compression_store_bytes();
    let store_bytes = store_res.as_ref().ok().copied();
    let process_bytes = memory::compressed_from_processes(processes);
    if let Some(bytes) = memory::choose_compressed_bytes(store_bytes, process_bytes) {
        return (Some(bytes), MemoryCompressionStatus::Measured(bytes));
    }
    let status = match store_res {
        Err(CoreError::AccessDenied) => MemoryCompressionStatus::PermissionDenied,
        Err(CoreError::NtStatus(code)) if code == STATUS_PRIVILEGE_NOT_HELD => {
            MemoryCompressionStatus::PermissionDenied
        }
        _ => MemoryCompressionStatus::Unavailable,
    };
    (None, status)
}

pub(crate) fn step_process_net_fallback<'a>(
    etw_net_valid: bool,
    tracker: &'a mut net::ProcessNetTracker,
    last_sample: &mut Option<Instant>,
    now: Instant,
    sample_fn: impl FnOnce(&'a mut net::ProcessNetTracker, f64) -> net::ProcessNetSample<'a>,
) -> Option<net::ProcessNetSample<'a>> {
    if etw_net_valid {
        tracker.reset();
        *last_sample = None;
        return None;
    }
    let elapsed = last_sample.map_or(0.0, |last| now.duration_since(last).as_secs_f64());
    *last_sample = Some(now);
    Some(sample_fn(tracker, elapsed))
}

struct AdapterFrame {
    net_adapters: Vec<NetworkAdapterSample>,
    next_net_adapters: HashMap<u64, net::NetworkCounters>,
    net_pending_luids: Vec<u64>,
}

fn sample_network(
    raw_adapters: Vec<net::CollectedAdapter>,
    previous: &HashMap<u64, net::NetworkCounters>,
    elapsed_secs: f64,
) -> AdapterFrame {
    let mut net_pending_luids = Vec::new();
    let mut next_net_adapters = HashMap::with_capacity(raw_adapters.len());
    let mut net_adapters = Vec::with_capacity(raw_adapters.len());
    for adapter in raw_adapters {
        let (rx_bytes_per_sec, tx_bytes_per_sec) = adapter
            .counters
            .comparable_rates(previous.get(&adapter.luid), elapsed_secs)
            .unwrap_or_else(|| {
                net_pending_luids.push(adapter.luid);
                (0, 0)
            });
        next_net_adapters.insert(adapter.luid, adapter.counters);
        net_adapters.push(NetworkAdapterSample {
            luid: adapter.luid,
            name: adapter.name,
            description: adapter.description,
            is_hardware: adapter.is_hardware,
            is_default_egress: adapter.is_default_egress,
            rx_bytes_per_sec,
            tx_bytes_per_sec,
            link_speed_bps: adapter.link_speed_bps,
        });
    }
    // Replacing (rather than extending) the baseline drops disappeared interfaces.
    AdapterFrame {
        net_adapters,
        next_net_adapters,
        net_pending_luids,
    }
}

