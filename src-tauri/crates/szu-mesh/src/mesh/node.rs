//! 进程内的 EasyTier 节点。
//!
//! 所有设备都跑在 `no_tun` 模式下：不创建 TUN 设备、不碰系统路由，也不需要
//! Android 的 VpnService。对等设备之间需要 TCP 时，走 EasyTier 的用户态数据面
//! （`ffi-dataplane`）：`bind_overlay` 在虚拟 IP 上监听，`connect_overlay` 直接
//! 拨虚拟网目标，二者都只影响本进程。
//!
//! 实例分两种角色（见 [`MeshRole`]）：
//!
//! - **公共中继**（[`super::public_node`]）：常驻、开放两组真实监听端口、连预置
//!   rendezvous，并为 `your-szu-life:*` 网络转发；
//! - **功能实例**（主自组网、配对、签到房间）：零监听端口，唯一初始 peer 是本机
//!   公共中继的 `ring://<instance-id>`，跨设备数据全部经公共网络中转。
//!
//! 这里是全应用**唯一**一处组装 EasyTier 配置的地方：网络身份、peer 列表、
//! 监听端口、中继白名单与各项 flag 都在 [`build_config_named`] 里确定。

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use easytier::instance::factory::{native_instance_manager, NativeInstanceManager};
use easytier_core::config::runtime::CoreInstanceRuntimeConfig;
use easytier_core::config::toml::{ConfigLoader as _, PeerConfig, TomlConfig};
use easytier_core::gateway::{DataPlaneTcpListener, DataPlaneTcpStream};
use easytier_core::instance::manager::ConfigFileControl;
use easytier_core::instance::{CoreConnectivityMode, CoreInstanceConfig, CoreInstanceHostConfig};

use super::identity::MeshIdentity;
use szu_core::ports;

/// 节点启动后等待虚拟 IP 分配的最长时间。
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const DATA_PLANE_TIMEOUT: Duration = Duration::from_secs(8);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// 全进程唯一的 EasyTier 实例管理器。
///
/// `ring://<instance-id>` 的注册表挂在 manager 内部的 `CoreProcessRuntime` 上，
/// 只有共享同一个 manager 的实例才能用它互连；而 `native_instance_manager()`
/// 每次调用都会新建一个 process runtime。若每个 Node 各建一个 manager，功能实例
/// 就连不上本机的公共中继。上游 `easytier-ffi` 也是同样的全局单例做法。
pub(crate) fn instance_manager() -> Arc<NativeInstanceManager> {
    static MANAGER: OnceLock<Arc<NativeInstanceManager>> = OnceLock::new();
    MANAGER
        .get_or_init(|| Arc::new(native_instance_manager()))
        .clone()
}

/// EasyTier 的各协议监听端口组。同一端口号只承载不同底层传输：tcp+udp 一组、
/// ws（TCP）+quic（UDP）一组；各组由统一端口模块分配互不相同的端口，只启用这
/// 两组（wg 面向 TUN 设备、wss 需 TLS 证书、faketcp 依赖 WinPcap/Npcap 的
/// `packet.dll`，均未启用）。只有常驻公共中继会绑定这些端口，功能实例零监听。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListenerPorts {
    /// tcp + udp 共用的端口。
    pub tcp_udp: u16,
    /// ws 与 quic 共用的端口（分别落在 TCP 与 UDP 上，不冲突）。
    pub ws_quic: u16,
}

/// 实例角色：决定监听端口、初始 peer 与中继白名单。
pub(crate) enum MeshRole {
    /// 常驻公共中继：固定大子网、连 `peers`（生产是预置 rendezvous），并为
    /// `your-szu-life:*` 中继。
    Public {
        listeners: ListenerPorts,
        peers: Vec<String>,
    },
    /// 功能实例：与公共中继使用同一套协议监听（tcp+udp / ws+quic，绑 `0.0.0.0`）以便
    /// 能被直连/打洞升级为 P2P；`peers` 是「`ring://` 本机公共中继（预热用）」+
    /// 「预热好的 rendezvous 端点（直连，账号网络只跨一层 foreign）」。
    Client {
        listeners: ListenerPorts,
        peers: Vec<String>,
        dhcp_cidr: &'static str,
    },
}

/// 主自组网实例名；另有常驻公共实例（见 [`super::public_node::INSTANCE_NAME`]）。
pub const DEFAULT_INSTANCE_NAME: &str = "your-szu-life-mesh";

/// 主自组网（同账号设备同步、同账号校园网共享）使用的 `/24` 子网。
pub(crate) const MESH_DHCP_CIDR: &str = "10.128.0.0/24";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayPeer {
    pub peer_id: u32,
    pub ipv4: Option<Ipv4Addr>,
    pub hostname: String,
    pub cost: i32,
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlaySelf {
    pub peer_id: u32,
    pub ipv4: Option<Ipv4Addr>,
    pub hostname: String,
}

/// 一个已经启动的 EasyTier 实例。Drop 前必须调用 [`Node::stop`]。
pub struct Node {
    manager: Arc<NativeInstanceManager>,
    instance_id: uuid::Uuid,
    /// 启动时写死的虚拟 IP；DHCP 之后一般不变，但以 `self_info()` 的实时值为准。
    boot_ipv4: Mutex<Option<Ipv4Addr>>,
}

impl Node {
    /// 启动主自组网实例。所有功能实例都依赖本机公共中继。
    pub async fn start(identity: &MeshIdentity, hostname: &str) -> Result<Self, String> {
        Self::start_named(identity, hostname, DEFAULT_INSTANCE_NAME, MESH_DHCP_CIDR).await
    }

    /// 以自定义网络身份与实例名启动一个功能实例（配对 host/client、签到房间共用）。
    ///
    /// 功能实例与公共中继使用同一套协议监听（tcp+udp / ws+quic，绑 `0.0.0.0`），因此
    /// 对端能拿到它的直连端点、有数据流量时 `lazy_p2p` 能升级为 P2P（不再只能经中继）。
    /// peer 有两类：本机常驻公共中继的 `ring://<instance-id>`（预热，供临时实例免去
    /// 冷启动发现）+ 已预热好的 rendezvous 端点（**直连**）。账号网络因此只跨一层
    /// foreign（相对 rendezvous），peer 发现才成立——若只经「把 public:init 当 foreign
    /// 的社区中继」中转，账号网络就成了 foreign-of-foreign，EasyTier 不会转发这种
    /// 嵌套的 peer 发现。
    pub async fn start_named(
        identity: &MeshIdentity,
        hostname: &str,
        instance_name: &str,
        dhcp_cidr: &'static str,
    ) -> Result<Self, String> {
        super::derp::ensure_started();
        let relay = super::public_node::ensure()
            .await
            .map_err(|error| format!("公共初始化节点未运行: {error}"))?;
        let mut peers = vec![format!("ring://{}", relay.instance_id())];
        peers.extend(resolved_relay_peers().await);
        let listeners = allocate_listener_ports()?;
        let toml = build_config_named(
            instance_name,
            identity,
            hostname,
            MeshRole::Client {
                listeners,
                peers,
                dhcp_cidr,
            },
        );
        let selected_derp = super::derp::selected_peers();
        Self::launch_managed(instance_name, &toml, &selected_derp).await
    }

    /// 启动常驻公共中继实例（见 [`super::public_node`]）。两组协议监听端口由端口
    /// 模块互异分配。
    pub(crate) async fn start_public(
        identity: &MeshIdentity,
        hostname: &str,
        instance_name: &str,
    ) -> Result<Self, String> {
        super::derp::ensure_started();
        let listeners = allocate_listener_ports()?;
        let toml = build_config_named(
            instance_name,
            identity,
            hostname,
            MeshRole::Public {
                listeners,
                peers: resolved_relay_peers().await,
            },
        );
        let selected_derp = super::derp::selected_peers();
        Self::launch_managed(instance_name, &toml, &selected_derp).await
    }

    /// 用已经组装好的 TOML 启动实例并等待虚拟 IP（测试辅助，不参与 DERP 热更新）。
    #[cfg(test)]
    async fn launch(instance_name: &str, toml: &str) -> Result<Self, String> {
        Self::launch_inner(instance_name, toml, None).await
    }

    /// 启动受管实例：在基准 peers 之上追加当前选出的最低延迟 DERP 节点，并登记模板
    /// 供后续选点变化时热更新。
    async fn launch_managed(
        instance_name: &str,
        toml: &str,
        selected_derp: &[String],
    ) -> Result<Self, String> {
        Self::launch_inner(instance_name, toml, Some(selected_derp)).await
    }

    async fn launch_inner(
        instance_name: &str,
        toml: &str,
        selected_derp: Option<&[String]>,
    ) -> Result<Self, String> {
        let config = TomlConfig::new_from_str(toml)
            .map_err(|error| format!("组网实例「{instance_name}」配置无效: {error:#}"))?;
        let template = match selected_derp {
            Some(selected) => {
                let template = CoreInstanceConfig::from_toml_with_host(&config, &native_host_config())
                    .map_err(|error| format!("组网实例「{instance_name}」配置归一化失败: {error:#}"))?;
                if !selected.is_empty() {
                    let mut peers = config.get_peers();
                    for peer in selected {
                        if let Ok(uri) = reqwest::Url::parse(peer) {
                            peers.push(PeerConfig {
                                uri,
                                peer_public_key: None,
                            });
                        }
                    }
                    config.set_peers(peers);
                }
                Some(template)
            }
            None => None,
        };
        let manager = instance_manager();
        let instance_id = manager
            .run_network_instance(config, ConfigFileControl::STATIC_CONFIG)
            .map_err(|error| format!("组网实例「{instance_name}」启动失败: {error:#}"))?;

        let node = Self {
            manager,
            instance_id,
            boot_ipv4: Mutex::new(None),
        };
        if let Err(error) = node.wait_ready().await {
            node.stop().await;
            return Err(error);
        }
        if let Some(template) = template {
            register_node_template(instance_id, template);
            let current = super::derp::selected_peers();
            if selected_derp.is_some_and(|used| used != current.as_slice()) {
                apply_derp_peers_to_instance(instance_id, &current).await;
            }
        }
        Ok(node)
    }

    /// 本实例的 EasyTier id；`ring://` 互连与日志定位都用它。
    pub fn instance_id(&self) -> uuid::Uuid {
        self.instance_id
    }

    async fn wait_ready(&self) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
        loop {
            let Some(instance) = self.manager.instance(self.instance_id) else {
                return Err("组网实例已退出".into());
            };
            if let Some(error) = instance.latest_error().filter(|error| !error.trim().is_empty()) {
                return Err(format!("组网实例启动失败: {error}"));
            }
            if instance.is_ready() {
                if let Some(ipv4) = instance
                    .node_snapshot()
                    .await
                    .ipv4_addr
                    .as_ref()
                    .and_then(parse_inet_address)
                {
                    if let Ok(mut cached) = self.boot_ipv4.lock() {
                        *cached = Some(ipv4);
                    }
                    return Ok(());
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err("组网实例启动超时（未分配到虚拟 IP）".into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn self_info(&self) -> Option<OverlaySelf> {
        let instance = self.manager.instance(self.instance_id)?;
        let snapshot = instance.node_snapshot().await;
        Some(OverlaySelf {
            peer_id: snapshot.peer_id,
            ipv4: snapshot
                .ipv4_addr
                .as_ref()
                .and_then(parse_inet_address)
                .or_else(|| self.boot_ipv4.lock().ok().and_then(|ip| *ip)),
            hostname: snapshot.hostname,
        })
    }

    pub async fn peers(&self) -> Vec<OverlayPeer> {
        let Some(instance) = self.manager.instance(self.instance_id) else {
            return Vec::new();
        };
        instance
            .route_snapshots()
            .await
            .into_iter()
            .map(|route| OverlayPeer {
                peer_id: route.peer_id,
                ipv4: route
                    .ipv4_addr
                    .as_ref()
                    .and_then(parse_inet_address),
                hostname: route.hostname,
                cost: route.cost,
                latency_ms: route
                    .path_latency
                    .checked_abs()
                    .map(|value| value as u64)
                    .filter(|value| *value > 0),
            })
            .collect()
    }

    /// 在虚拟网的 `port` 上监听，只接受虚拟网内的连接。
    pub async fn bind_overlay(&self, port: u16) -> Result<DataPlaneTcpListener, String> {
        self.manager
            .data_plane_tcp_bind(&self.instance_id, port, DATA_PLANE_TIMEOUT)
            .await
            .map_err(|error| format!("监听虚拟网端口 {port} 失败: {error}"))
    }

    /// 拨虚拟网内的 `peer:port`。
    pub async fn connect_overlay(
        &self,
        peer: Ipv4Addr,
        port: u16,
    ) -> Result<DataPlaneTcpStream, String> {
        self.manager
            .data_plane_tcp_connect(
                &self.instance_id,
                SocketAddr::new(peer.into(), port),
                CONNECT_TIMEOUT,
            )
            .await
            .map_err(|error| format!("连接虚拟网 {peer}:{port} 失败: {error}"))
    }

    pub async fn stop(&self) {
        unregister_node_template(self.instance_id);
        let _ = self
            .manager
            .delete_network_instances([self.instance_id])
            .await;
    }
}

/// 与 EasyTier 原生实例工厂（`NativeInstanceFactory`）一致的宿主能力配置，用于归一化
/// 运行时配置模板；否则热更新会用默认宿主配置覆盖掉平台相关字段（如 smoltcp、ICMP
/// 失败策略等）。
fn native_host_config() -> CoreInstanceHostConfig {
    CoreInstanceHostConfig {
        hostname_fallback: None,
        host_routing: Default::default(),
        force_exit_node: cfg!(target_env = "ohos"),
        allow_interface_bind: !cfg!(any(
            target_os = "android",
            target_os = "ios",
            target_env = "ohos"
        )),
        // workspace 的 easytier 通过 ffi-dataplane -> socks5 -> smoltcp 启用该能力。
        smoltcp_available: true,
        requires_smoltcp: cfg!(any(target_os = "android", target_os = "ios")),
        icmp_failure_is_fatal: cfg!(not(any(
            target_os = "android",
            target_os = "ios",
            target_env = "ohos"
        ))),
        public_ipv6_provider_supported: false,
        gateway_enabled: true,
        proxy_enabled: true,
        vpn_portal_enabled: false,
        magic_dns_enabled: false,
        kcp_enabled: false,
        quic_enabled: true,
        udp_broadcast_enabled: false,
        upnp_enabled: false,
        tcp_hole_punching_enabled: false,
        ignore_unsupported_config: false,
        connectivity: CoreConnectivityMode::Full,
        easytier_version: easytier::VERSION.to_owned(),
        endpoint_protocols: CoreInstanceHostConfig::default().endpoint_protocols,
    }
}

static NODE_TEMPLATES: OnceLock<Mutex<HashMap<uuid::Uuid, CoreInstanceConfig>>> = OnceLock::new();

fn node_templates() -> &'static Mutex<HashMap<uuid::Uuid, CoreInstanceConfig>> {
    NODE_TEMPLATES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_node_template(instance_id: uuid::Uuid, template: CoreInstanceConfig) {
    if let Ok(mut templates) = node_templates().lock() {
        templates.insert(instance_id, template);
    }
}

fn unregister_node_template(instance_id: uuid::Uuid) {
    if let Ok(mut templates) = node_templates().lock() {
        templates.remove(&instance_id);
    }
}

/// 以基准配置为底，追加当前选出的 DERP 节点生成运行时配置（保留网络身份、密钥、
/// 服务配置与基准 peers，不含上一次选点遗留的节点）。
fn runtime_config_with_derp_peers(
    base: &CoreInstanceConfig,
    derp_peers: &[String],
) -> CoreInstanceRuntimeConfig {
    let mut config = base.clone();
    let mut pinned = config.peer.snapshot.pinned_peers;
    for peer in derp_peers {
        if let Ok(url) = reqwest::Url::parse(peer) {
            if !pinned.iter().any(|(existing, _)| existing == &url) {
                pinned.push((url, None));
            }
        }
    }
    config.peer.snapshot.pinned_peers = pinned;
    CoreInstanceRuntimeConfig {
        services: config.connectivity.runtime,
        peer: Arc::new(config.peer.snapshot),
    }
}

/// DERP 选点变化后热更新所有运行中实例；已消失的实例顺手清理模板登记。
pub(crate) async fn apply_derp_peers_to_all(derp_peers: &[String]) {
    let entries: Vec<(uuid::Uuid, CoreInstanceConfig)> = match node_templates().lock() {
        Ok(templates) => templates
            .iter()
            .map(|(id, template)| (*id, template.clone()))
            .collect(),
        Err(_) => return,
    };
    if entries.is_empty() {
        return;
    }
    let manager = instance_manager();
    for (instance_id, template) in entries {
        let Some(instance) = manager.instance(instance_id) else {
            unregister_node_template(instance_id);
            continue;
        };
        let runtime = runtime_config_with_derp_peers(&template, derp_peers);
        if let Err(error) = instance.update_runtime_config(runtime).await {
            log::warn!("更新实例 {instance_id} 的 DERP peers 失败: {error:#}");
        }
    }
}

async fn apply_derp_peers_to_instance(instance_id: uuid::Uuid, derp_peers: &[String]) {
    let template = match node_templates().lock() {
        Ok(templates) => templates.get(&instance_id).cloned(),
        Err(_) => None,
    };
    let Some(template) = template else {
        return;
    };
    let Some(instance) = instance_manager().instance(instance_id) else {
        return;
    };
    let runtime = runtime_config_with_derp_peers(&template, derp_peers);
    if let Err(error) = instance.update_runtime_config(runtime).await {
        log::warn!("更新实例 {instance_id} 的 DERP peers 失败: {error:#}");
    }
}

/// `cidr::Ipv4Inet` 与 proto 的 `Ipv4Inet` 都实现了 `Display`（形如 `10.126.126.2/24`），
/// 统一按字符串取地址部分，避免依赖其内部类型。
fn parse_inet_address(value: &impl std::fmt::Display) -> Option<Ipv4Addr> {
    value
        .to_string()
        .split('/')
        .next()
        .and_then(|address| address.parse().ok())
}

/// 公共中继配置入口（node 测试使用）；运行时统一走 [`build_config_named`]。
#[cfg(test)]
fn build_public_config(identity: &MeshIdentity, hostname: &str, listeners: &ListenerPorts) -> String {
    build_config_named(
        super::public_node::INSTANCE_NAME,
        identity,
        hostname,
        MeshRole::Public {
            listeners: *listeners,
            peers: preset_peers(),
        },
    )
}

/// 功能实例配置入口（node 测试使用）。
#[cfg(test)]
fn build_client_config(identity: &MeshIdentity, hostname: &str, relay_peer: &str) -> String {
    build_config_named(
        DEFAULT_INSTANCE_NAME,
        identity,
        hostname,
        MeshRole::Client {
            listeners: ListenerPorts {
                tcp_udp: 54220,
                ws_quic: 54221,
            },
            peers: vec![relay_peer.to_owned()],
            dhcp_cidr: MESH_DHCP_CIDR,
        },
    )
}

/// 组装一份 EasyTier TOML 配置；`instance_name` 只用于管理器内的展示区分。
///
/// 两种角色都用同一套协议监听（tcp+udp / ws+quic，绑 `0.0.0.0`）与
/// `your-szu-life:*` 中继白名单（覆盖本项目全部网络，绝不放开 `"*"`）；差异只在
/// 子网（公共中继用固定 `/9`、功能实例按作用域显式指定 CIDR）与 peers（功能实例是
/// 「`ring://` 本机公共中继」+「已预热的 rendezvous 端点」，让账号网络只跨一层 foreign）。
pub(crate) fn build_config_named(
    instance_name: &str,
    identity: &MeshIdentity,
    hostname: &str,
    role: MeshRole,
) -> String {
    let (dhcp, listeners, peers, relay_whitelist) = match &role {
        MeshRole::Public { listeners, peers } => (
            format!("dhcp = \"{}\"", super::public_node::DHCP_CIDR),
            *listeners,
            peers.clone(),
            super::public_node::RELAY_WHITELIST,
        ),
        MeshRole::Client {
            listeners,
            peers,
            dhcp_cidr,
        } => (
            format!("dhcp = \"{dhcp_cidr}\""),
            *listeners,
            peers.clone(),
            super::public_node::RELAY_WHITELIST,
        ),
    };
    let listeners = format!(
        "listeners = [\"tcp://0.0.0.0:{tcp_udp}\", \"udp://0.0.0.0:{tcp_udp}\", \
         \"ws://0.0.0.0:{ws_quic}\", \"quic://0.0.0.0:{ws_quic}\"]",
        tcp_udp = listeners.tcp_udp,
        ws_quic = listeners.ws_quic,
    );
    let mut out = String::new();
    out.push_str(&format!("instance_name = \"{}\"\n", escape_toml(instance_name)));
    out.push_str(&format!("hostname = \"{}\"\n", escape_toml(hostname)));
    out.push_str(&dhcp);
    out.push('\n');
    out.push_str(&listeners);
    out.push_str("\n\n");
    out.push_str("[network_identity]\n");
    out.push_str(&format!(
        "network_name = \"{}\"\n",
        escape_toml(&identity.network_name)
    ));
    out.push_str(&format!(
        "network_secret = \"{}\"\n\n",
        escape_toml(&identity.network_secret)
    ));
    // 不写密钥：EasyTier 解析 TOML 时会调用 normalize_secure_mode_config，自己生成
    // 随机的每设备 x25519 密钥对并经 route peer info 广播公钥（官方 --secure-mode 行为）。
    out.push_str("[secure_mode]\n");
    out.push_str("enabled = true\n\n");
    for peer in peers {
        out.push_str("[[peer]]\n");
        out.push_str(&format!("uri = \"{}\"\n\n", escape_toml(&peer)));
    }
    out.push_str("[flags]\n");
    out.push_str("no_tun = true\n");
    // Android / 普通用户都没有绑定物理网卡的权限；关掉后仍可通过中继与打洞组网。
    out.push_str("bind_device = false\n");
    out.push_str("disable_upnp = true\n");
    out.push_str("enable_encryption = true\n");
    out.push_str("encryption_algorithm = \"aes-gcm\"\n");
    out.push_str("latency_first = true\n");
    // 只在真的有数据要发给某个 peer 时才尝试 P2P（EasyTier 会按最近 30s 的数据流量
    // 记一条“有流量”标记）。默认的积极打洞会在这里变成持续噪声：常驻公共中继处在
    // 「所有安装共用一个公共网络」的全局网络里，功能实例则只有本机中继一个固定
    // peer，空闲时也会每 5 秒对网络里每个已知 peer 发起 TCP/UDP 打洞；失败后上游
    // 不会退避（`hole_punch::tcp` 的 blacklist 只在 InvalidServiceKey 时写入），
    // 于是手机被系统挂起、对端处于对称 NAT / 家庭路由不做 hairpin 等情况下，同一条
    // `hole punching task failed ... Timeout` 会一直刷到路由过期才停。
    out.push_str("lazy_p2p = true\n");
    out.push_str(&format!(
        "relay_network_whitelist = \"{}\"\n",
        escape_toml(relay_whitelist)
    ));
    out
}

fn escape_toml(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\\' => "\\\\".to_string(),
            '"' => "\\\"".to_string(),
            '\n' | '\r' | '\t' => " ".to_string(),
            c if c.is_control() => " ".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// 根目录 `easytier-peers.json` 的结构：预置 rendezvous 节点与额外的 DERP map
/// 连接组（URL 数组；每组独立展开全部节点，由 [`super::derp`] 测速选出最低延迟的
/// 若干节点加入 peers）。
#[derive(serde::Deserialize, Default)]
struct PeersFile {
    #[serde(default)]
    peers: Vec<String>,
    #[serde(default, rename = "derpMapGroups")]
    derp_map_groups: Vec<String>,
}

fn load_peers_file() -> PeersFile {
    match serde_json::from_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../easytier-peers.json"))) {
        Ok(parsed) => parsed,
        Err(error) => {
            log::warn!("easytier-peers.json 无法解析，按空列表处理: {error}");
            PeersFile::default()
        }
    }
}

/// 读取根目录预置的 rendezvous 节点。
///
/// 列表为空或全部不可达时节点仍能启动，只是无法发现跨网设备；这里只做格式校验，
/// 不因为单个坏条目放弃整份列表。
fn preset_peers() -> Vec<String> {
    load_peers_file()
        .peers
        .into_iter()
        .filter_map(|raw| match validate_peer_uri(&raw) {
            Some(uri) => Some(uri),
            None => {
                log::warn!("忽略非法的预置 peer: {raw}");
                None
            }
        })
        .collect()
}

/// 预置 DERP map 连接组 URL 列表（每个 URL 是一组）。
pub(crate) fn preset_derp_map_groups() -> Vec<String> {
    load_peers_file()
        .derp_map_groups
        .into_iter()
        .map(|source| source.trim().to_owned())
        .filter(|source| !source.is_empty())
        .collect()
}

/// 进程级「预热的 rendezvous 端点」：首次使用时把预置发现协议（txt/srv/http）展开
/// 成具体端点并缓存。公共中继启动时先预热，功能实例直连 rendezvous 时复用同一份
/// 结果——临时功能实例（配对、签到房间）无需各自再冷解析一遍。DERP map 连接组不
/// 在这里展开，见 [`super::derp`]。
async fn resolved_relay_peers() -> Vec<String> {
    static RESOLVED: tokio::sync::OnceCell<Vec<String>> = tokio::sync::OnceCell::const_new();
    RESOLVED
        .get_or_init(|| async {
            let fetch = super::discovery::HickoryHttpFetch::new();
            super::discovery::expand_discovery_peers(&preset_peers(), &fetch).await
        })
        .await
        .clone()
}

/// 为每个实例分配一组互异的监听端口（tcp+udp 共用、ws+quic 共用）。公共中继与
/// 功能实例都开同一套协议监听，功能实例才能被对端直连/打洞升级为 P2P。
fn allocate_listener_ports() -> Result<ListenerPorts, String> {
    let mut allocated = ports::reserve_wildcard_n(ports::PortService::Mesh, 2)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|allocation| allocation.port);
    Ok(ListenerPorts {
        tcp_udp: allocated.next().expect("已请求 2 个端口"),
        ws_quic: allocated.next().expect("已请求 2 个端口"),
    })
}

/// 只接受 `tcp://` / `udp://` / `ws://` / `wss://` / `quic://`
/// 形式的 `host:port`、无端口的 `txt://` 发现域（端点由 DNS TXT/SRV 解析）与
/// `derp://host[:port]` 中继（省略端口时默认 443），拒绝带凭据、路径或查询串的
/// 地址。`faketcp://` 不在白名单里：该 feature 未编译进本应用（见 workspace
/// `Cargo.toml` 的说明），连它只会在运行时失败。
pub(crate) fn validate_peer_uri(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let url = reqwest::Url::parse(raw).ok()?;
    let scheme = url.scheme();
    let is_discovery = scheme == "txt";
    let port_optional = is_discovery || scheme == "derp";
    if !matches!(scheme, "tcp" | "udp" | "ws" | "wss" | "quic" | "derp") && !is_discovery {
        return None;
    }
    if url.host_str().is_none() || (url.port().is_none() && !port_optional) {
        return None;
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    if url.path() != "/" && !url.path().is_empty() {
        return None;
    }
    Some(raw.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> MeshIdentity {
        MeshIdentity {
            network_name: "your-szu-life:self:0011223344556677".into(),
            network_secret: "a".repeat(64),
            student_id: "0000".into(),
        }
    }

    fn test_listener_ports() -> ListenerPorts {
        ListenerPorts {
            tcp_udp: 54210,
            ws_quic: 54211,
        }
    }

    /// 功能实例的测试配置；`ring://` 对端用固定 uuid。
    fn client_config(hostname: &str) -> String {
        build_client_config(
            &identity(),
            hostname,
            "ring://00000000-0000-0000-0000-000000000001",
        )
    }

    #[test]
    fn public_config_opens_every_protocol_and_relays_only_our_networks() {
        let toml = build_public_config(&identity(), "public-init", &test_listener_ports());
        assert!(toml.contains("dhcp = \"10.0.0.0/9\""));
        assert!(toml.contains(
            "listeners = [\"tcp://0.0.0.0:54210\", \"udp://0.0.0.0:54210\", \
             \"ws://0.0.0.0:54211\", \"quic://0.0.0.0:54211\"]"
        ));
        // faketcp 会把 pnet_datalink 链进产物（Windows 上强依赖 WinPcap 的
        // packet.dll），因此监听列表里不允许再出现它。
        assert!(!toml.contains("faketcp"));
        assert!(toml.contains("relay_network_whitelist = \"your-szu-life:*\""));
        // rpc_portal 不在当前 EasyTier 的 TOML schema 里，写了也会被忽略；不要再输出。
        assert!(!toml.contains("rpc_portal"));
        for peer in preset_peers() {
            assert!(toml.contains(&format!("uri = \"{peer}\"")));
        }
        assert!(TomlConfig::new_from_str(&toml).is_ok());
    }

    #[test]
    fn client_config_opens_the_same_listeners_and_relays_only_our_networks() {
        let toml = client_config("设备 A");
        assert!(toml.contains("dhcp = \"10.128.0.0/24\""));
        // 功能实例与公共中继使用同一套协议监听，才能被对端直连/打洞升级为 P2P。
        assert!(toml.contains(
            "listeners = [\"tcp://0.0.0.0:54220\", \"udp://0.0.0.0:54220\", \
             \"ws://0.0.0.0:54221\", \"quic://0.0.0.0:54221\"]"
        ));
        // 功能实例也设为 your-szu-life:* 中继白名单（覆盖本项目网络，绝不放开 "*"）。
        assert!(toml.contains("relay_network_whitelist = \"your-szu-life:*\""));
        assert!(toml.contains("[[peer]]\nuri = \"ring://00000000-0000-0000-0000-000000000001\""));
        // 测试辅助只塞入 ring 对端；生产还会追加预热好的 rendezvous 端点，见 start_named。
        assert_eq!(toml.matches("[[peer]]").count(), 1);
        assert!(!toml.contains("rpc_portal"));
        assert!(TomlConfig::new_from_str(&toml).is_ok());
    }

    #[test]
    fn client_config_carries_ring_and_rendezvous_peers() {
        let toml = build_config_named(
            DEFAULT_INSTANCE_NAME,
            &identity(),
            "设备 A",
            MeshRole::Client {
                listeners: test_listener_ports(),
                peers: vec![
                    "ring://00000000-0000-0000-0000-000000000001".into(),
                    "tcp://relay.example:11010".into(),
                ],
                dhcp_cidr: MESH_DHCP_CIDR,
            },
        );
        assert_eq!(toml.matches("[[peer]]").count(), 2);
        assert!(toml.contains("uri = \"ring://00000000-0000-0000-0000-000000000001\""));
        assert!(toml.contains("uri = \"tcp://relay.example:11010\""));
        assert!(toml.contains("relay_network_whitelist = \"your-szu-life:*\""));
        assert!(TomlConfig::new_from_str(&toml).is_ok());
    }

    #[test]
    fn config_is_no_tun_and_has_no_exit_or_proxy_network() {
        for toml in [
            build_public_config(&identity(), "public-init", &test_listener_ports()),
            client_config("设备 A"),
        ] {
            assert!(toml.contains("no_tun = true"));
            assert!(toml.contains("bind_device = false"));
            assert!(toml.contains("encryption_algorithm = \"aes-gcm\""));
            // 空闲时不盲目打洞：TCP 打洞失败在上游不退避，会在对端不可达期间每 5 秒
            // 刷一条 ERROR。两种角色都要保留「有流量才 P2P」的语义。
            assert!(toml.contains("lazy_p2p = true"));
            assert!(!toml.contains("proxy_network"));
            assert!(!toml.contains("exit_node"));
        }
    }

    #[test]
    fn network_identity_is_serialized_in_the_identity_table() {
        let toml = client_config("device");
        assert!(toml.contains("[network_identity]"));
        assert!(toml.contains("network_name = \"your-szu-life:self:0011223344556677\""));
        assert!(toml.contains(&format!("network_secret = \"{}\"", "a".repeat(64))));
        assert!(TomlConfig::new_from_str(&toml).is_ok());
    }

    #[test]
    fn secure_mode_is_enabled_and_easytier_generates_the_keypair() {
        let toml = client_config("device");
        assert!(toml.contains("[secure_mode]"));
        assert!(toml.contains("enabled = true"));
        let config = TomlConfig::new_from_str(&toml).expect("配置应能解析");
        use easytier_core::config::toml::ConfigLoader as _;
        let secure = config
            .get_secure_mode()
            .expect("EasyTier 应在解析时归一化 [secure_mode] 段");
        assert!(secure.enabled);
        let private = secure.local_private_key.expect("应已随机生成私钥");
        let public = secure.local_public_key.expect("应已派生公钥");
        assert!(!private.is_empty());
        assert!(!public.is_empty());
        assert_ne!(private, public);
    }

    #[test]
    fn hostname_is_escaped() {
        let toml = build_client_config(
            &identity(),
            "a\"b\\c",
            "ring://00000000-0000-0000-0000-000000000001",
        );
        assert!(toml.contains("hostname = \"a\\\"b\\\\c\""));
        assert!(TomlConfig::new_from_str(&toml).is_ok());
    }

    #[test]
    fn txt_discovery_peer_uri_is_accepted() {
        assert_eq!(
            validate_peer_uri("txt://example.com").as_deref(),
            Some("txt://example.com")
        );
        assert!(validate_peer_uri("http://example.com").is_none());
    }

    #[test]
    fn peer_uri_validation_rejects_unexpected_shapes() {
        assert_eq!(
            validate_peer_uri("tcp://example.com:11010").as_deref(),
            Some("tcp://example.com:11010")
        );
        assert!(validate_peer_uri("http://example.com:11010").is_none());
        assert!(validate_peer_uri("tcp://example.com").is_none());
        assert!(validate_peer_uri("tcp://user:pw@example.com:11010").is_none());
        assert!(validate_peer_uri("tcp://example.com:11010/path").is_none());
        // 该 feature 未编译进产物，配置里出现也只会到运行时才失败，直接拒掉。
        assert!(validate_peer_uri("faketcp://example.com:11010").is_none());
    }

    #[test]
    fn preset_derp_map_groups_include_tailscale_default() {
        assert_eq!(
            preset_derp_map_groups(),
            vec!["https://controlplane.tailscale.com/derpmap/default".to_string()]
        );
    }

    #[test]
    fn config_with_derp_peer_passes_easytier_capability_validation() {
        let identity = MeshIdentity {
            network_name: "your-szu-life:self:0011223344556677".into(),
            network_secret: "a1".repeat(32),
            student_id: "0000".into(),
        };
        let toml = build_config_named(
            DEFAULT_INSTANCE_NAME,
            &identity,
            "设备 A",
            MeshRole::Client {
                listeners: test_listener_ports(),
                peers: vec![
                    "ring://00000000-0000-0000-0000-000000000001".into(),
                    "derp://derp1f.tailscale.com:443".into(),
                ],
                dhcp_cidr: MESH_DHCP_CIDR,
            },
        );
        assert!(toml.contains("uri = \"derp://derp1f.tailscale.com:443\""));
        assert_capability_valid(&toml);
    }

    #[test]
    fn runtime_config_update_keeps_keys_and_replaces_selected_derp_peers() {
        let identity = MeshIdentity {
            network_name: "your-szu-life:self:0011223344556677".into(),
            network_secret: "a1".repeat(32),
            student_id: "0000".into(),
        };
        let toml = build_config_named(
            DEFAULT_INSTANCE_NAME,
            &identity,
            "设备 A",
            MeshRole::Client {
                listeners: test_listener_ports(),
                peers: vec![
                    "ring://00000000-0000-0000-0000-000000000001".into(),
                    "tcp://relay.example:11010".into(),
                ],
                dhcp_cidr: MESH_DHCP_CIDR,
            },
        );
        let toml_config = TomlConfig::new_from_str(&toml).expect("配置应能解析");
        let base = CoreInstanceConfig::from_toml(&toml_config).expect("配置应能归一化");
        let first = runtime_config_with_derp_peers(&base, &["derp://a.example:443".into()]);
        let second = runtime_config_with_derp_peers(&base, &["derp://b.example:443".into()]);
        let first_key = first
            .peer
            .runtime
            .secure_mode
            .as_ref()
            .and_then(|mode| mode.local_private_key.clone());
        let second_key = second
            .peer
            .runtime
            .secure_mode
            .as_ref()
            .and_then(|mode| mode.local_private_key.clone());
        assert!(first_key.is_some());
        assert_eq!(first_key, second_key);
        let has_derp = |config: &CoreInstanceRuntimeConfig, host: &str| {
            config
                .peer
                .pinned_peers
                .iter()
                .any(|(url, _)| url.scheme() == "derp" && url.host_str() == Some(host))
        };
        assert!(has_derp(&first, "a.example"));
        assert!(!has_derp(&first, "b.example"));
        assert!(has_derp(&second, "b.example"));
        assert!(!has_derp(&second, "a.example"));
        assert!(second
            .peer
            .pinned_peers
            .iter()
            .any(|(url, _)| url.scheme() == "ring"));
    }

    #[test]
    fn derp_peer_uri_allows_optional_port() {
        assert_eq!(
            validate_peer_uri("derp://relay.example.com").as_deref(),
            Some("derp://relay.example.com")
        );
        assert_eq!(
            validate_peer_uri("derp://relay.example.com:8443").as_deref(),
            Some("derp://relay.example.com:8443")
        );
        assert!(validate_peer_uri("derp://user:pw@relay.example.com").is_none());
        assert!(validate_peer_uri("derp://relay.example.com/path").is_none());
    }

    #[test]
    fn inet_display_is_parsed_to_an_address() {
        assert_eq!(
            parse_inet_address(&"10.126.126.2/24").map(|ip| ip.to_string()),
            Some("10.126.126.2".to_string())
        );
        assert!(parse_inet_address(&"not-an-address").is_none());
    }

    #[test]
    fn instance_subnets_are_scoped_and_disjoint() {
        fn cidr(value: &str) -> (u32, u32) {
            let (base, bits) = value.split_once('/').unwrap();
            let base = u32::from(base.parse::<Ipv4Addr>().unwrap());
            let bits: u32 = bits.parse().unwrap();
            let mask = if bits == 0 {
                0
            } else {
                u32::MAX << (32 - bits)
            };
            (base & mask, mask)
        }
        fn contains(network: (u32, u32), ip: Ipv4Addr) -> bool {
            u32::from(ip) & network.1 == network.0
        }
        let public = cidr(crate::mesh::public_node::DHCP_CIDR);
        let mesh = cidr(MESH_DHCP_CIDR);
        let room = cidr(crate::mesh::share_room::DHCP_CIDR);
        let pair = cidr(crate::mesh::pair_login::PAIR_DHCP_CIDR);
        assert_eq!(crate::mesh::public_node::DHCP_CIDR, "10.0.0.0/9");
        assert_eq!(MESH_DHCP_CIDR, "10.128.0.0/24");
        assert_eq!(crate::mesh::share_room::DHCP_CIDR, "10.129.0.0/16");
        assert_eq!(crate::mesh::pair_login::PAIR_DHCP_CIDR, "10.130.0.0/24");
        assert!(contains(public, "10.127.0.0".parse().unwrap()));
        assert!(!contains(public, "10.128.0.0".parse().unwrap()));
        let networks = [mesh, room, pair];
        for network in networks {
            assert!(!contains(public, Ipv4Addr::from(network.0)));
        }
        for (index, network) in networks.iter().enumerate() {
            for (other_index, other) in networks.iter().enumerate() {
                if index != other_index {
                    assert!(!contains(*network, Ipv4Addr::from(other.0)));
                }
            }
        }
        assert!(crate::mesh::public_node::is_public_init_ip(
            "10.127.12.34".parse().unwrap()
        ));
        assert!(!crate::mesh::public_node::is_public_init_ip(
            "10.128.0.1".parse().unwrap()
        ));
    }

    /// 真实创建一次实例（不启动），确保生成的 TOML 通过 EasyTier 的能力校验。
    /// 缺 `dhcp-ipv4` / `icmp-proxy` 等 feature 时，这里会像运行时一样报错。
    ///
    /// 每个用例都新建一个一次性 manager：`create` 会把实例登记进 manager 的实例表，
    /// 用进程级单例会让这些从未启动的实例一直留在静态表里。
    fn assert_capability_valid(toml: &str) {
        let manager = native_instance_manager();
        let config = TomlConfig::new_from_str(toml).expect("配置应能解析");
        let instance = manager
            .create(config, ())
            .expect("配置应通过 EasyTier 的能力校验");
        drop(instance);
    }

    #[test]
    fn public_config_passes_easytier_capability_validation() {
        assert_capability_valid(&build_public_config(
            &identity(),
            "public-init",
            &ListenerPorts {
                tcp_udp: 54298,
                ws_quic: 54297,
            },
        ));
    }

    #[test]
    fn client_config_passes_easytier_capability_validation() {
        assert_capability_valid(&client_config("测试设备"));
    }

    async fn launch_client(
        instance_name: &str,
        identity: &MeshIdentity,
        hostname: &str,
        relay: &Node,
        extra_peers: &[String],
    ) -> Node {
        let mut peers = vec![format!("ring://{}", relay.instance_id())];
        peers.extend(extra_peers.iter().cloned());
        let listeners = allocate_listener_ports().expect("测试实例应能分配监听端口");
        let toml = build_config_named(
            instance_name,
            identity,
            hostname,
            MeshRole::Client {
                listeners,
                peers,
                dhcp_cidr: MESH_DHCP_CIDR,
            },
        );
        Node::launch(instance_name, &toml)
            .await
            .unwrap_or_else(|error| panic!("功能实例 {instance_name} 应能启动: {error}"))
    }

    async fn wait_for_peer(node: &Node, hostname: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
        loop {
            let peers = node.peers().await;
            if peers.iter().any(|peer| peer.hostname == hostname) {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{hostname} 没有出现在对端列表里: {peers:?}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// 两台设备（各自进程）的公共中继经真实 TCP 互连，功能实例仍只经 ring 连本机
    /// 公共中继——这是线上实际拓扑。验证跨设备账号网络 peer 发现成立。
    #[tokio::test]
    #[ignore = "启动真实 EasyTier 实例（十秒级、绑定端口）；诊断 foreign network 传播时手动运行"]
    async fn clients_behind_direct_relays_find_each_other() {
        let public = crate::mesh::identity::public_identity();
        let toml_a = build_config_named(
            "test-relay-a",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54310,
                    ws_quic: 54311,
                },
                peers: Vec::new(),
            },
        );
        let relay_a = Node::launch("test-relay-a", &toml_a)
            .await
            .expect("公共中继 A 应能启动");
        let toml_b = build_config_named(
            "test-relay-b",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54312,
                    ws_quic: 54313,
                },
                peers: vec!["tcp://127.0.0.1:54310".to_string()],
            },
        );
        let relay_b = Node::launch("test-relay-b", &toml_b)
            .await
            .expect("公共中继 B 应能启动");

        let account = MeshIdentity {
            network_name: "your-szu-life:self:0011223344556677".into(),
            network_secret: "b".repeat(64),
            student_id: "0000".into(),
        };
        let client_a = launch_client("test-client-a", &account, "客户端A", &relay_a, &[]).await;
        let client_b = launch_client("test-client-b", &account, "客户端B", &relay_b, &[]).await;

        wait_for_peer(&client_a, "客户端B").await;
        wait_for_peer(&client_b, "客户端A").await;

        client_a.stop().await;
        client_b.stop().await;
        relay_b.stop().await;
        relay_a.stop().await;
    }

    /// 线上真正需要的拓扑：一个「同账号网络之外的、真正加入 `your-szu-life:public:init`
    /// 的成员中继」R 作为公共中枢，两台设备的公共中继 A/B 各自通过 TCP 连到 R（等价
    /// 于线上连到自建公共中继），功能实例仍只经 ring 连本机公共中继。此时账号网络对
    /// R 是**单层** foreign network，跨设备 peer 发现应成立。
    ///
    /// 反例见 [`clients_behind_different_relays_find_each_other_over_ring`]：若 A/B 只
    /// 能经「把 public:init 当作 foreign network 的社区中继」互连（社区中继不是 public:init
    /// 成员），账号网络就成了 foreign-of-foreign，EasyTier 不会转发这种嵌套的 peer 发现。
    #[tokio::test]
    #[ignore = "启动真实 EasyTier 实例（十秒级、绑定端口）；验证公共中继作为同网络成员中继时的手动运行"]
    async fn clients_behind_member_relay_find_each_other() {
        let public = crate::mesh::identity::public_identity();
        // R：真正加入 public:init 的成员中继（自建公共中继）。
        let toml_r = build_config_named(
            "test-member-relay",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54410,
                    ws_quic: 54411,
                },
                peers: Vec::new(),
            },
        );
        let member = Node::launch("test-member-relay", &toml_r)
            .await
            .expect("成员中继 R 应能启动");
        // A/B：两台设备的公共中继，均通过 TCP 连到 R。
        let toml_a = build_config_named(
            "test-relay-a",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54412,
                    ws_quic: 54413,
                },
                peers: vec!["tcp://127.0.0.1:54410".to_string()],
            },
        );
        let relay_a = Node::launch("test-relay-a", &toml_a)
            .await
            .expect("公共中继 A 应能启动");
        let toml_b = build_config_named(
            "test-relay-b",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54414,
                    ws_quic: 54415,
                },
                peers: vec!["tcp://127.0.0.1:54410".to_string()],
            },
        );
        let relay_b = Node::launch("test-relay-b", &toml_b)
            .await
            .expect("公共中继 B 应能启动");

        let account = MeshIdentity {
            network_name: "your-szu-life:self:cafebabedeadbeef".into(),
            network_secret: "b".repeat(64),
            student_id: "0000".into(),
        };
        let client_a = launch_client("test-client-a", &account, "客户端A", &relay_a, &[]).await;
        let client_b = launch_client("test-client-b", &account, "客户端B", &relay_b, &[]).await;

        wait_for_peer(&client_a, "客户端B").await;
        wait_for_peer(&client_b, "客户端A").await;

        client_a.stop().await;
        client_b.stop().await;
        relay_b.stop().await;
        relay_a.stop().await;
        member.stop().await;
    }

    /// 线上目标形态：设备的公共中继 P 作为预热节点连到共享 rendezvous R，功能实例 F
    /// **同时**（a）经 ring 连本机 P、(b）直连 R。账号网络相对 R 只跨一层 foreign，
    /// 因此跨设备 peer 发现成立；P 只是预热/本地中继，不参与跨设备发现的关键路径。
    #[tokio::test]
    #[ignore = "启动多个真实 EasyTier 实例（十秒级、绑定端口）；验证单层直连 rendezvous 拓扑时手动运行"]
    async fn clients_discover_each_other_with_direct_rendezvous() {
        let public = crate::mesh::identity::public_identity();
        // R：自建公共中继（真正的 public:init 成员），作为共享 rendezvous。
        let toml_r = build_config_named(
            "test-rendezvous",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54510,
                    ws_quic: 54511,
                },
                peers: Vec::new(),
            },
        );
        let rendezvous = Node::launch("test-rendezvous", &toml_r)
            .await
            .expect("rendezvous R 应能启动");
        let r_peer = "tcp://127.0.0.1:54510".to_string();
        // 两台设备各自的公共中继（预热节点），都连到 R。
        let toml_pa = build_config_named(
            "test-pub-a",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54512,
                    ws_quic: 54513,
                },
                peers: vec![r_peer.clone()],
            },
        );
        let pub_a = Node::launch("test-pub-a", &toml_pa)
            .await
            .expect("预热节点 A 应能启动");
        let toml_pb = build_config_named(
            "test-pub-b",
            &public,
            crate::mesh::public_node::HOSTNAME,
            MeshRole::Public {
                listeners: ListenerPorts {
                    tcp_udp: 54514,
                    ws_quic: 54515,
                },
                peers: vec![r_peer.clone()],
            },
        );
        let pub_b = Node::launch("test-pub-b", &toml_pb)
            .await
            .expect("预热节点 B 应能启动");

        let account = MeshIdentity {
            network_name: "your-szu-life:self:facefeedfacefeed".into(),
            network_secret: "b".repeat(64),
            student_id: "0000".into(),
        };
        // 功能实例：ring 连本机预热节点 + 直连 R。
        let client_a =
            launch_client("test-client-a", &account, "客户端A", &pub_a, &[r_peer.clone()]).await;
        let client_b =
            launch_client("test-client-b", &account, "客户端B", &pub_b, &[r_peer.clone()]).await;

        wait_for_peer(&client_a, "客户端B").await;
        wait_for_peer(&client_b, "客户端A").await;

        client_a.stop().await;
        client_b.stop().await;
        pub_b.stop().await;
        pub_a.stop().await;
        rendezvous.stop().await;
    }
}
