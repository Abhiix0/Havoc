pub mod baseline;
pub mod compatibility;
pub mod dependency_lock;
#[allow(dead_code)] // The desktop has no public provisioning command yet.
mod dependency_provisioning;
pub mod execution;
pub mod experiment;
pub mod intelligence;
pub mod node_test;
pub mod project;
mod pytest;

use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo<'a> {
    pub product_name: &'static str,
    pub app_version: &'a str,
    pub core_version: &'static str,
}

pub fn app_info(app_version: &str) -> AppInfo<'_> {
    AppInfo {
        product_name: "HAVOC",
        app_version,
        core_version: env!("CARGO_PKG_VERSION"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_product_identity_and_compiled_core_version() {
        let info = app_info(env!("CARGO_PKG_VERSION"));
        assert_eq!(info.product_name, "HAVOC");
        assert_eq!(info.core_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(info.app_version, info.core_version);
    }

    #[test]
    fn preserves_the_callers_application_version() {
        assert_eq!(app_info("2.3.4").app_version, "2.3.4");
    }
}

pub mod isolation;
pub mod mutation;
pub mod mutation_plan;
pub mod mutation_results;
pub mod mutation_run;
pub mod registry;
pub mod runtime;
pub mod runtime_results;
pub mod safety;
pub mod snapshot;
pub mod source;
pub mod unittest;
