//! HTTPS for plugins that hold `net:<host>`. The host crate has already
//! checked the URL and permission; this adds no redirects, a timeout and a
//! response size cap.

use std::io::Read;
use std::time::Duration;

use freebv_plugin_host::{HttpRequest, HttpResponse, Net};

pub struct UreqNet {
    agent: ureq::Agent,
}

impl UreqNet {
    pub fn new() -> UreqNet {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(concat!("FreeBV-plugin/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        UreqNet { agent }
    }
}

impl Net for UreqNet {
    fn send(&self, r: &HttpRequest, max: usize) -> Result<HttpResponse, String> {
        let mut req = ureq::http::Request::builder()
            .method(r.method.as_str())
            .uri(r.url.as_str());
        for h in &r.headers {
            req = req.header(h.name.as_str(), h.value.as_str());
        }
        let req = req.body(r.body.clone()).map_err(|e| e.to_string())?;
        let resp = self.agent.run(req).map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let headers = (resp.headers().iter())
            .filter_map(|(k, v)| {
                Some(freebv_plugin_host::Header {
                    name: k.as_str().to_owned(),
                    value: v.to_str().ok()?.to_owned(),
                })
            })
            .collect();
        let mut body = Vec::new();
        resp.into_body()
            .into_reader()
            .take(max as u64)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}
