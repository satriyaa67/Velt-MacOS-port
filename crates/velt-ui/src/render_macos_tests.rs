//! Native macOS CoreGraphics/CoreText rendering verification:
//! - deterministic pixel and glyph-orientation checks;
//! - full VeltUi showcase renders across Velt Paper, Fluent and Neutral themes.

use crate::painter::{FontStyle, Painter, Rect, TextAlign};
use crate::theme::{AccentColor, Theme, ThemeId, ThemeMode};
use crate::{ActiveTab, VeltUi};
use std::sync::Arc;
use velt_core::{
    ProcessCategory, ProcessGroup, ProcessSample, SystemSnapshot, SystemSummary,
    i18n::{Language, ResolvedLang},
};
use velt_state::AppState;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE;

fn col(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

#[test]
fn coregraphics_primitives_and_glyphs_render_in_top_left_orientation() {
    let mut p = Painter::new(96, 100).expect("painter");
    let factory = p.d2d_factory().clone();
    unsafe {
        let size = D2D_SIZE_U {
            width: 320,
            height: 220,
        };
        let target = factory
            .CreateCompatibleRenderTarget(None, Some(&size), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)
            .expect("offscreen target");
        let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = target.as_ref().clone();
        p.begin_offscreen(rt, 320, 220, col(1.0, 1.0, 1.0, 1.0)).expect("begin");

        // Pure red rectangle at top-left (x=10..50, y=10..50).
        p.fill_rect(Rect::new(10.0, 10.0, 40.0, 40.0), &col(1.0, 0.0, 0.0, 1.0));
        // Pure blue rectangle at bottom-left (y=180..210).
        p.fill_rect(Rect::new(10.0, 180.0, 40.0, 20.0), &col(0.0, 0.0, 1.0, 1.0));
        // Upright capital L glyph: its horizontal foot must be near the bottom of its box.
        p.draw_text(
            "L",
            Rect::new(120.0, 120.0, 60.0, 50.0),
            FontStyle::HeroFigure,
            TextAlign::Left,
            &col(0.0, 0.0, 0.0, 1.0),
        );
        p.end_offscreen().expect("end");

        let bmp = target.GetBitmap().expect("bitmap");
        let px = bmp.pixels_bgra();
        assert_eq!(px.len(), 320 * 220 * 4);
        let pixel = |x: usize, y: usize| -> (u8, u8, u8, u8) {
            let i = (y * 320 + x) * 4;
            // Premultiplied BGRA order: B, G, R, A.
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let top = pixel(20, 20);
        assert!(top.2 > 240 && top.0 < 15 && top.3 > 240, "top-left red rect pixel wrong: {top:?}");
        let bottom = pixel(20, 190);
        assert!(bottom.0 > 240 && bottom.2 < 15 && bottom.3 > 240, "bottom blue rect pixel wrong: {bottom:?}");

        let mut dark_pts = Vec::new();
        for y in 115..175 {
            for x in 115..185 {
                let (b, _, r, a) = pixel(x, y);
                if b < 100 && r < 100 && a > 180 {
                    dark_pts.push((x, y));
                }
            }
        }
        assert!(!dark_pts.is_empty(), "L glyph did not render any dark pixels");
        let min_y = dark_pts.iter().map(|p| p.1).min().unwrap();
        let max_y = dark_pts.iter().map(|p| p.1).max().unwrap();
        let h = (max_y - min_y).max(4);
        let band = (h / 4).max(1);
        let top_ink: usize = dark_pts.iter().filter(|p| p.1 < min_y + band).count();
        let bot_ink: usize = dark_pts.iter().filter(|p| p.1 + band > max_y).count();
        assert!(max_y > min_y + 10, "L glyph too short: {min_y}..{max_y}");
        assert!(
            bot_ink > top_ink,
            "L glyph foot is not at bottom (upside-down text?): top_ink={top_ink}, bot_ink={bot_ink}"
        );

        let w = p.measure_text_width("Hello Velt CoreGraphics", FontStyle::Body);
        assert!(w > 60.0 && w < 600.0, "unexpected text width {w}");
        let s = "Éditeur process";
        let off = p.hit_test_text_offset(s, FontStyle::Body, w.min(30.0));
        assert!(off <= s.len() && s.is_char_boundary(off), "non-boundary hit offset {off}");
    }
}

fn mock_process(
    idx: u32,
    pid: u32,
    name: &str,
    desc: &str,
    cpu: f32,
    mem_mb: u64,
    group: ProcessGroup,
    category: ProcessCategory,
    visible: bool,
    user: &str,
) -> ProcessSample {
    ProcessSample {
        pid,
        ppid: if pid > 100 { 600 } else { 1 },
        name: name.to_owned(),
        group,
        cpu_percent: cpu,
        private_working_set: mem_mb * 1024 * 1024,
        working_set_size: (mem_mb + 40) * 1024 * 1024,
        disk_bytes_per_sec: ((idx * 37) % 900) as u64 * 1024,
        net_bps: ((idx * 53) % 600) as u64 * 2048,
        threads: 8 + (idx * 7) % 90,
        handles: 200 + (idx * 131) % 4000,
        priority_base: 8,
        is_suspended: false,
        session_id: 1,
        commit_bytes: (mem_mb + 20) * 1024 * 1024,
        kernel_percent: (cpu * 0.25).min(cpu),
        user_percent: (cpu * 0.75).max(0.0),
        read_total_bytes: 50_000_000 + idx as u64 * 1_000_000,
        write_total_bytes: 20_000_000 + idx as u64 * 400_000,
        create_time: 133_900_000_000_000_000 + pid as i64 * 10_000_000,
        exe_path: Arc::from(format!("C:\\Program Files\\{desc}\\{name}").into_boxed_str()),
        file_description: Arc::from(desc.to_owned().into_boxed_str()),
        window_title: if visible { format!("{desc}") } else { String::new() },
        subprocess_role: None,
        semantic_tag: velt_core::SemanticTag::None,
        user: Arc::from(user.to_owned().into_boxed_str()),
        arch: "x64".to_owned(),
        integrity: "Medium".to_owned(),
        is_efficiency_mode: idx % 13 == 0,
        is_hung: false,
        has_visible_window: visible,
        category,
        gpu_percent: if visible { ((idx * 3) % 25) as f32 } else { 0.0 },
        context_switches: 1200 + idx as u64 * 900,
        hard_faults: (idx * 2) % 40,
        paged_pool_bytes: 1_200_000,
        non_paged_pool_bytes: 400_000,
        gpu_dedicated_bytes: if group == ProcessGroup::App { 120 * 1024 * 1024 } else { 0 },
        gpu_shared_bytes: 30 * 1024 * 1024,
        command_line: Arc::from(name.to_owned().into_boxed_str()),
        file_version: Arc::from("124.0.6367.119".to_owned().into_boxed_str()),
        webview_host_name: Arc::from("".to_owned().into_boxed_str()),
        webview_host_exe_path: Arc::from("".to_owned().into_boxed_str()),
    }
}

fn showcase_state() -> AppState {
    velt_core::i18n::set_current_lang(ResolvedLang::EnUs);
    let mut state = AppState::new();
    let cpu_series: Vec<f32> = (0..60)
        .map(|i| 22.0 + ((i * 17) % 29) as f32 + (i as f32 * 0.13).sin() * 5.0)
        .collect();
    let mem_total = 32u64 * 1024 * 1024 * 1024;
    for (idx, &cpu) in cpu_series.iter().enumerate() {
        let snap = SystemSnapshot {
            timestamp_ms: 1_765_000_000_000 + idx as u64 * 1000,
            summary: SystemSummary {
                cpu_pending: false,
                cpu_source: velt_core::CpuSource::PdhTime,
                gpu_pending: false,
                total_cpu_percent: cpu,
                cpu_time_percent: Some(cpu),
                memory_used_bytes: 14_600_000_000,
                memory_total_bytes: mem_total,
                memory_committed_bytes: 19_200_000_000,
                memory_commit_limit_bytes: 36_800_000_000,
                memory_compressed_bytes: Some(1_200_000_000),
                memory_compression_status: velt_core::MemoryCompressionStatus::Measured(1_200_000_000),
                disk_active_available: true,
                disk_throughput_available: true,
                disk_active_percent: 6.2,
                disk_max_active_percent: 14.0,
                disk_total_bytes_per_sec: 18_000_000,
                net_rx_bytes_per_sec: 4_200_000,
                net_tx_bytes_per_sec: 680_000,
                cpu_name: "Intel(R) Core(TM) Ultra 7 155H".to_owned(),
                cpu_mhz: 4300,
                cpu_mhz_is_live: true,
                net_adapter_name: "Intel Wi-Fi 6E".to_owned(),
                process_count: 186,
                thread_count: 2940,
                handle_count: 118_420,
                logical_cpus: 16,
                per_core_cpu: (0..16).map(|c| (cpu + (c as f32 % 5.0) * 4.0).min(99.0)).collect(),
                gpu_name: "NVIDIA GeForce RTX 4070 Laptop GPU".to_owned(),
                gpu_vram_total_bytes: 8 * 1024 * 1024 * 1024,
                gpu_vram_used_bytes: 2_600_000_000,
                gpu_utilization_percent: 24.0,
                process_net_pending: false,
                network_status: velt_core::SampleStatus::Ready,
                port_status: velt_core::SampleStatus::Ready,
                ..Default::default()
            },
            processes: Vec::new(),
            ports: Vec::new(),
        };
        state.apply_snapshot(Arc::new(snap));
    }

    let specs = [
        ("chrome.exe", "Google Chrome", 14.2, 1840, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("Code.exe", "Visual Studio Code", 8.6, 1240, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("WeChat.exe", "WeChat", 3.4, 860, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("msedge.exe", "Microsoft Edge", 2.8, 720, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("explorer.exe", "Mac OS Explorer", 1.4, 210, true, ProcessGroup::App, ProcessCategory::Windows, "ersin"),
        ("Spotify.exe", "Spotify", 2.1, 520, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("MacOSTerminal", "Mac OS Terminal", 1.9, 180, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("rust-analyzer.exe", "Rust Analyzer", 12.4, 1420, false, ProcessGroup::Background, ProcessCategory::Background, "ersin"),
        ("cargo.exe", "Cargo Build Tool", 18.0, 310, false, ProcessGroup::Background, ProcessCategory::Background, "ersin"),
        ("node.exe", "Node.js Runtime", 4.2, 460, false, ProcessGroup::Background, ProcessCategory::Background, "ersin"),
        ("dwm.exe", "Desktop Window Manager", 3.1, 120, false, ProcessGroup::System, ProcessCategory::Windows, "SYSTEM"),
        ("svchost.exe", "Service Host: Local System", 1.2, 48, false, ProcessGroup::System, ProcessCategory::Windows, "SYSTEM"),
        ("svchost.exe", "Service Host: Network Service", 0.8, 34, false, ProcessGroup::System, ProcessCategory::Windows, "NETWORK SERVICE"),
        ("RuntimeBroker.exe", "Runtime Broker", 0.4, 32, false, ProcessGroup::System, ProcessCategory::Windows, "ersin"),
        ("SecurityHealthService.exe", "Mac OS Security", 0.6, 22, false, ProcessGroup::System, ProcessCategory::Windows, "SYSTEM"),
        ("MsMpEng.exe", "Antimalware Service Executable", 4.8, 340, false, ProcessGroup::Background, ProcessCategory::Background, "SYSTEM"),
        ("System", "System", 0.9, 12, false, ProcessGroup::System, ProcessCategory::Windows, "SYSTEM"),
        ("Telegram.exe", "Telegram Desktop", 1.1, 390, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("Docker Desktop.exe", "Docker Desktop", 2.4, 680, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
        ("OUTLOOK.EXE", "Microsoft Outlook", 0.9, 410, true, ProcessGroup::App, ProcessCategory::App, "ersin"),
    ];
    let mut procs: Vec<ProcessSample> = specs
        .iter()
        .enumerate()
        .map(|(i, (n, d, c, m, v, g, cat, u))| {
            mock_process(i as u32, 1200 + (i as u32) * 84, n, d, *c, *m, *g, *cat, *v, u)
        })
        .collect();
    // Additional browser child processes for Simple grouping badges.
    for extra in 0..16u32 {
        procs.push(mock_process(
            50 + extra,
            5000 + extra * 19,
            "chrome.exe",
            "Google Chrome",
            (extra % 4) as f32 * 0.6,
            140 + (extra as u64 * 17) % 120,
            ProcessGroup::App,
            ProcessCategory::App,
            false,
            "ersin",
        ));
    }
    let mut final_snap = SystemSnapshot {
        timestamp_ms: 1_765_000_060_000,
        summary: SystemSummary {
            cpu_pending: false,
            total_cpu_percent: 34.6,
            cpu_time_percent: Some(34.6),
            memory_used_bytes: 14_600_000_000,
            memory_total_bytes: mem_total,
            ..state.latest.as_ref().map(|s| s.summary.clone()).unwrap_or_default()
        },
        processes: procs,
        ports: Vec::new(),
    };
    final_snap.summary.cpu_name = "Intel(R) Core(TM) Ultra 7 155H".to_owned();
    final_snap.summary.logical_cpus = 16;
    final_snap.summary.per_core_cpu = (0..16).map(|c| (34.6 - (c as f32 * 1.7)).max(2.0)).collect();
    final_snap.summary.gpu_name = "NVIDIA GeForce RTX 4070 Laptop GPU".to_owned();
    final_snap.summary.gpu_utilization_percent = 24.0;
    final_snap.summary.gpu_vram_total_bytes = 8 * 1024 * 1024 * 1024;
    final_snap.summary.gpu_vram_used_bytes = 2_600_000_000;
    final_snap.summary.net_rx_bytes_per_sec = 4_200_000;
    final_snap.summary.net_tx_bytes_per_sec = 680_000;
    final_snap.summary.network_status = velt_core::SampleStatus::Ready;
    state.apply_snapshot(Arc::new(final_snap));
    state
}

#[test]
#[ignore = "writes showcase PNGs to VELT_SHOT_DIR or target/macos-screenshots"]
fn render_macos_showcase_screenshots() {
    let out_dir = std::env::var_os("VELT_SHOT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/macos-screenshots")
        });
    std::fs::create_dir_all(&out_dir).unwrap();

    let state = showcase_state();
    let mut configs = vec![
        ("paper-processes-light.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::Processes),
        ("paper-performance-light.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::Performance),
        ("paper-memory-light.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::MemoryCleaner),
        ("paper-settings-dark.png", ThemeId::VeltPaper, ThemeMode::Dark, ActiveTab::Settings),
        ("paper-processes-dark.png", ThemeId::VeltPaper, ThemeMode::Dark, ActiveTab::Processes),
    ];
    #[cfg(feature = "theme-fluent")]
    {
        configs.push(("fluent-processes-light.png", ThemeId::Fluent, ThemeMode::Light, ActiveTab::Processes));
        configs.push(("fluent-performance-light.png", ThemeId::Fluent, ThemeMode::Light, ActiveTab::Performance));
    }
    #[cfg(feature = "theme-neutral")]
    {
        configs.push(("neutral-processes-light.png", ThemeId::Neutral, ThemeMode::Light, ActiveTab::Processes));
    }
    let (w, h) = (1440u32, 860u32);
    for (name, id, mode, tab) in configs {
        let mut ui = VeltUi::new_with_font_scale(96, 100).expect("ui");
        ui.set_language(Language::EnUs, ResolvedLang::EnUs);
        ui.set_theme_id(id);
        ui.theme = Theme::for_theme(id, mode, AccentColor::Cobalt, None);
        ui.theme_follow_system = false;
        ui.motion_enabled = false;
        ui.tab_fade = 1.0;
        ui.onboarding_open = false;
        ui.active_tab = tab;
        ui.resize(w, h, 96);

        unsafe {
            let size = D2D_SIZE_U { width: w, height: h };
            let target = ui
                .painter
                .d2d_factory()
                .CreateCompatibleRenderTarget(None, Some(&size), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)
                .expect("target");
            let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = target.as_ref().clone();
            ui.paint_offscreen_at_dpi(rt, w, h, 96, &state).expect("paint");
            let bmp = target.GetBitmap().expect("bmp");
            let path = out_dir.join(name);
            bmp.save_png(&path.to_string_lossy()).expect("save png");
            eprintln!("SAVED {}", path.display());
        }
    }
}

#[test]
#[ignore]
fn render_live_macos_telemetry_gallery() {
    use velt_core::i18n::{Language, ResolvedLang};

    velt_core::i18n::set_current_lang(ResolvedLang::EnUs);
    let mut collector = velt_core::SystemCollector::new_fast().expect("collector");
    collector.set_extra_cols_mask(u32::MAX);
    collector.init_telemetry();
    let first = collector.collect_fast_initial().expect("initial collect");
    let mut state = AppState::new();
    state.apply_snapshot(Arc::new(first));
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(420));
        if let Ok(snap) = collector.collect() {
            state.apply_snapshot(Arc::new(snap));
        }
    }
    drop(collector);

    let out_dir = std::env::var("VELT_LIVE_GALLERY_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/tmp/velt_live_gallery"));
    std::fs::create_dir_all(&out_dir).unwrap();

    let (w, h, dpi) = (2480u32, 1560u32, 192u32); // 1240x780 DIP @ 2x Retina
    let mut jobs = vec![
        ("paper-processes-light-live.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::Processes),
        ("paper-performance-light-live.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::Performance),
        ("paper-memory-light-live.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::MemoryCleaner),
        ("paper-processes-dark-live.png", ThemeId::VeltPaper, ThemeMode::Dark, ActiveTab::Processes),
        ("paper-settings-dark-live.png", ThemeId::VeltPaper, ThemeMode::Dark, ActiveTab::Settings),
    ];
    #[cfg(feature = "plus")]
    jobs.push(("paper-kernel-plus-live.png", ThemeId::VeltPaper, ThemeMode::Light, ActiveTab::Kernel));
    #[cfg(feature = "theme-fluent")]
    {
        jobs.push(("fluent-processes-light-live.png", ThemeId::Fluent, ThemeMode::Light, ActiveTab::Processes));
        jobs.push(("fluent-performance-light-live.png", ThemeId::Fluent, ThemeMode::Light, ActiveTab::Performance));
    }
    #[cfg(feature = "theme-neutral")]
    {
        jobs.push(("neutral-processes-light-live.png", ThemeId::Neutral, ThemeMode::Light, ActiveTab::Processes));
        jobs.push(("neutral-performance-light-live.png", ThemeId::Neutral, ThemeMode::Light, ActiveTab::Performance));
    }

    #[cfg(feature = "plus")]
    let live_hw = Some(velt_core::plus::query_hardware_sensors());

    for (name, id, mode, tab) in jobs {
        let mut ui = VeltUi::new_with_font_scale(dpi, 100).expect("ui");
        ui.set_language(Language::EnUs, ResolvedLang::EnUs);
        ui.set_theme_id(id);
        ui.theme = Theme::for_theme(id, mode, AccentColor::Cobalt, None);
        ui.theme_follow_system = false;
        ui.motion_enabled = false;
        ui.tab_fade = 1.0;
        ui.onboarding_open = false;
        ui.set_active_tab(tab);
        #[cfg(feature = "plus")]
        if tab == ActiveTab::Kernel {
            ui.plus.hardware_sensors = live_hw.clone();
            ui.plus.pawnio_status = live_hw.as_ref().map(|h| h.pawnio.clone());
        }

        unsafe {
            let size = D2D_SIZE_U { width: w, height: h };
            let target = ui
                .painter
                .d2d_factory()
                .CreateCompatibleRenderTarget(None, Some(&size), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)
                .expect("target");
            let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = target.as_ref().clone();
            ui.paint_offscreen_at_dpi(rt, w, h, dpi, &state).expect("paint");
            let bmp = target.GetBitmap().expect("bmp");
            assert_eq!(bmp.pixels_bgra().len(), (w * h * 4) as usize);
            let path = out_dir.join(name);
            bmp.save_png(&path.to_string_lossy()).expect("save png");
            eprintln!("SAVED LIVE GALLERY {}", path.display());
        }
    }
}

#[cfg(feature = "plus")]
#[test]
#[ignore]
fn render_live_plus_kernel_audit_views() {
    use velt_core::i18n::{Language, ResolvedLang};
    use crate::PlusKernelTab;

    velt_core::i18n::set_current_lang(ResolvedLang::EnUs);
    let drivers = velt_core::plus::enumerate_kernel_drivers(true).expect("kmutil drivers + signature verify");
    assert!(drivers.len() > 10, "expected real loaded kexts");
    let pools1 = velt_core::plus::query_pool_tags().expect("zprint pool tags 1");
    assert!(!pools1.is_empty());
    std::thread::sleep(std::time::Duration::from_millis(900));
    let pools2 = velt_core::plus::query_pool_tags().expect("zprint pool tags 2");
    let big_pools = velt_core::plus::query_big_pools().expect("zprint big zones");

    let out_dir = std::path::PathBuf::from("/tmp/velt_live_gallery");
    std::fs::create_dir_all(&out_dir).unwrap();
    let (w, h, dpi) = (2480u32, 1560u32, 192u32);

    let views = [
        ("plus-drivers-live.png", PlusKernelTab::Drivers, crate::PlusAuditView::Drivers),
        ("plus-pools-live.png", PlusKernelTab::Pools, crate::PlusAuditView::PoolTags),
        ("plus-bigpools-live.png", PlusKernelTab::Pools, crate::PlusAuditView::BigPools),
    ];
    for (name, ktab, aview) in views {
        let mut ui = VeltUi::new_with_font_scale(dpi, 100).expect("ui");
        ui.set_language(Language::EnUs, ResolvedLang::EnUs);
        ui.set_theme_id(ThemeId::VeltPaper);
        ui.theme = Theme::for_theme(ThemeId::VeltPaper, ThemeMode::Light, AccentColor::Cobalt, None);
        ui.motion_enabled = false;
        ui.tab_fade = 1.0;
        ui.onboarding_open = false;
        ui.set_active_tab(ActiveTab::Kernel);
        ui.plus.kernel_tab = ktab;
        ui.plus.audit_view = aview;
        ui.plus.drivers = drivers.clone();
        let _ = &pools1;
        ui.plus.record_pool_tags(pools1.clone());
        ui.plus.record_pool_tags(pools2.clone());
        ui.plus.big_pools = big_pools.clone();

        unsafe {
            let size = D2D_SIZE_U { width: w, height: h };
            let target = ui
                .painter
                .d2d_factory()
                .CreateCompatibleRenderTarget(None, Some(&size), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)
                .expect("target");
            let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = target.as_ref().clone();
            ui.paint_offscreen_at_dpi(rt, w, h, dpi, &AppState::new()).expect("paint");
            let bmp = target.GetBitmap().expect("bmp");
            let path = out_dir.join(name);
            bmp.save_png(&path.to_string_lossy()).expect("save png");
            eprintln!("SAVED PLUS AUDIT {}", path.display());
        }
    }
}

#[test]
#[ignore]
fn render_macos_system_config_labels_check() {
    use velt_core::i18n::{Language, ResolvedLang};
    velt_core::i18n::set_current_lang(ResolvedLang::EnUs);
    let out_dir = std::env::var("VELT_LIVE_GALLERY_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/tmp/velt_live_gallery"));
    std::fs::create_dir_all(&out_dir).unwrap();
    let (w, h, dpi) = (2480u32, 1560u32, 192u32);
    let mut ui = VeltUi::new_with_font_scale(dpi, 100).expect("ui");
    ui.set_language(Language::EnUs, ResolvedLang::EnUs);
    ui.set_theme_id(ThemeId::VeltPaper);
    ui.theme = Theme::for_theme(ThemeId::VeltPaper, ThemeMode::Light, AccentColor::Cobalt, None);
    ui.motion_enabled = false;
    ui.tab_fade = 1.0;
    ui.onboarding_open = false;
    ui.set_active_tab(ActiveTab::Settings);
    ui.set_settings_category(5);
    unsafe {
        let size = D2D_SIZE_U { width: w, height: h };
        let target = ui
            .painter
            .d2d_factory()
            .CreateCompatibleRenderTarget(None, Some(&size), None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)
            .expect("target");
        let rt: windows::Win32::Graphics::Direct2D::ID2D1RenderTarget = target.as_ref().clone();
        ui.paint_offscreen_at_dpi(rt, w, h, dpi, &AppState::new()).expect("paint");
        let bmp = target.GetBitmap().expect("bmp");
        let path = out_dir.join("paper-settings-system-mac-os.png");
        bmp.save_png(&path.to_string_lossy()).expect("save png");
        eprintln!("SAVED {}", path.display());
    }
}
