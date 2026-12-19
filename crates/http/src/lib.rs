use std::time::Duration;
pub use ureq::Agent;

pub enum Status {
    RejectErrors,
    ReturnAll,
}

pub fn https(connect_secs: u64, total_secs: u64, status: Status) -> Agent {
    let config = Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(matches!(status, Status::RejectErrors))
        .timeout_connect(Some(Duration::from_secs(connect_secs)))
        .timeout_global(Some(Duration::from_secs(total_secs)));
    #[cfg(target_os = "macos")]
    let config = config.tls_config(
        ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build(),
    );
    config.build().new_agent()
}

#[test]
fn providers_use_bounded_https_without_redirects() {
    for (policy, reject) in [(Status::RejectErrors, true), (Status::ReturnAll, false)] {
        let client = https(3, 8, policy);
        let config = client.config();
        assert!(config.https_only());
        assert_eq!(config.max_redirects(), 0);
        assert_eq!(config.http_status_as_error(), reject);
        assert_eq!(config.timeouts().connect, Some(Duration::from_secs(3)));
        assert_eq!(config.timeouts().global, Some(Duration::from_secs(8)));
    }
}
