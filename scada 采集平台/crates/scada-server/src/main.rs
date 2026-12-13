mod adapters;
mod api;
mod collector;
mod config;
mod jetlinks;
mod notifier;
mod simulator;
mod state;
mod store;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tracing_subscriber::EnvFilter;

use crate::config::{Config, ProtocolType};

#[derive(Default)]
struct Args {
    demo: bool,
    help: bool,
    config: Option<String>,
    port: Option<u16>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--demo" => args.demo = true,
            "--config" => {
                let value = it
                    .next()
                    .ok_or_else(|| "--config 需要一个文件路径".to_string())?;
                if value.starts_with("--") {
                    return Err("--config 需要一个文件路径".into());
                }
                args.config = Some(value);
            }
            "--port" => {
                let value = it
                    .next()
                    .ok_or_else(|| "--port 需要一个端口号".to_string())?;
                let port: u16 = value
                    .parse()
                    .map_err(|_| format!("--port 端口号非法: {}", value))?;
                args.port = Some(port);
            }
            "-h" | "--help" => args.help = true,
            other => return Err(format!("未知参数: {other}")),
        }
    }
    Ok(args)
}

/// 监听 Ctrl+C 与 Unix SIGTERM，供 axum 优雅停机使用。
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %e, "监听 Ctrl+C 失败");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(e) => tracing::error!(error = %e, "监听 SIGTERM 失败"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("收到退出信号，正在优雅停机…");
}

fn print_help() {
    println!(
        r#"rust-scada - Rust 工业 SCADA 边缘网关 + Web 监控

用法:
  scada-server [选项]

选项:
  --demo              启动内置 Modbus TCP 模拟器（按配置中的 [tags.sim] 生成数据）
  --config <文件>      指定 TOML 配置文件（默认读取 ./config.toml）
  --port <端口>        Web 服务端口（默认 8080）
  -h, --help          显示帮助

场景示例:
  scada-server --demo                                  # 内置水处理站
  scada-server --demo --config configs/pv-microgrid.toml   # 光伏储能 + 柴发微电网
  scada-server --demo --config configs/greenhouse.toml     # 智慧大棚
  scada-server --demo --config configs/factory.toml        # 制造业产线
"#
    );
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = match parse_args() {
        Ok(args) => args,
        Err(e) => {
            eprintln!("参数错误: {e}");
            print_help();
            return Err(anyhow::anyhow!(e));
        }
    };
    if args.help {
        print_help();
        return Ok(());
    }

    let mut cfg = Config::load(args.config.as_deref())?;
    if let Some(port) = args.port {
        cfg.server.port = port;
    }
    cfg.normalize();
    cfg.validate()?;

    tracing::info!(
        site = %cfg.site.name,
        scenario = %cfg.site.scenario,
        tags = cfg.tags.len(),
        alarms = cfg.alarms.len(),
        devices = cfg.effective_devices().len(),
        "加载站点配置"
    );

    let devices = cfg.effective_devices();
    let tags = Arc::new(scada_core::TagEngine::new(cfg.tags.clone()));
    let alarms = Mutex::new(scada_core::AlarmEngine::new(cfg.alarms.clone()));
    let historian = Arc::new(store::HistorianStore::open(&cfg.historian).await?);
    let initial_history_points = historian.count_samples().await.unwrap_or(0);
    let notifier = Arc::new(notifier::Notifier::new(cfg.webhooks.clone()));
    tracing::info!(backend = historian.backend_name(), "历史存储已初始化");

    let state = Arc::new(state::AppState::new(
        cfg.clone(),
        tags,
        alarms,
        historian,
        notifier,
    ));
    state
        .history_points
        .store(initial_history_points, std::sync::atomic::Ordering::Relaxed);

    if args.demo {
        use std::collections::BTreeMap;
        let mut grouped: BTreeMap<String, Vec<scada_core::TagDef>> = BTreeMap::new();
        for d in devices
            .iter()
            .filter(|d| d.protocol == ProtocolType::ModbusTcp)
        {
            let bind = format!("{}:{}", d.host, d.port);
            let dev_tags: Vec<_> = cfg
                .tags
                .iter()
                .filter(|t| t.device_id == d.id)
                .cloned()
                .collect();
            grouped.entry(bind).or_default().extend(dev_tags);
        }
        if grouped.is_empty() {
            let bind = format!(
                "{}:{}",
                cfg.collector.modbus_host, cfg.collector.modbus_port
            );
            grouped.insert(bind, cfg.tags.clone());
        }
        for (bind, sim_tags) in grouped {
            tokio::spawn(async move {
                if let Err(e) = simulator::run(&bind, sim_tags).await {
                    tracing::error!(%bind, error = %e, "内置 Modbus 模拟器退出");
                }
            });
        }
        tracing::info!("演示模式：已启动内置 Modbus TCP 模拟器");
    }

    for device in devices {
        tokio::spawn(collector::run_device(state.clone(), device));
    }
    tokio::spawn(collector::run_alarm_loop(state.clone()));
    jetlinks::spawn(state.clone());

    // 每小时清理一次超过保留期的历史样本
    {
        let state = state.clone();
        let retention_days = cfg.historian.retention_days.max(1);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                interval.tick().await;
                let cutoff = scada_core::now_ms() - retention_days * 86_400_000;
                match state.historian.purge_before(cutoff).await {
                    Ok(n) if n > 0 => tracing::info!(removed = n, "已清理过期历史样本"),
                    Ok(_) => {}
                    Err(e) => tracing::error!(error = %e, "清理历史样本失败"),
                }
            }
        });
    }

    let addr: SocketAddr = format!("{}:{}", cfg.server.bind, cfg.server.port).parse()?;
    let app = api::router(state.clone());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("SCADA Web 监控已启动: http://{}", addr);
    tracing::info!("API: /api/snapshot  /api/devices  /api/history/:tag  /ws");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}
