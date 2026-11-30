//! Platform runtime: boot, pools, migrations, RLS, gateway, and HTTP middleware.

pub mod admin;
pub mod bill_pipeline;
pub mod boot;
pub mod builder;
pub mod builder_llm;
pub mod data_api;
pub mod db;
pub mod declarative;
pub mod events;
pub mod gateway;
pub mod http;
pub mod migrations;
pub mod plugin_schema;
pub mod plugins;
pub mod print_transport;
pub mod profiles;
pub mod registry;
pub mod sandbox;
pub mod sandbox_gift;
pub mod settings;
pub mod shop_profile;
pub mod signing;

pub use boot::{BootConfig, Platform};
pub use db::{Pools, TenantTxExt};
pub use gateway::CapabilityGateway;
pub use plugins::{EnabledPlugins, PluginLifecycle, PluginStateStore};
