use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;

const USER_AGENT: &str = "nowplaying/1.0 (personal use; https://lrclib.net)";
const TIMEOUT: Duration = Duration::from_secs(10);
const LARGEST: u64 = 64 * 1024 * 1024;

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    let config = Agent::config_builder().timeout_global(Some(TIMEOUT)).user_agent(USER_AGENT);
    config.build().into()
});

pub fn missing(error: &ureq::Error) -> bool {
    matches!(error, ureq::Error::StatusCode(404))
}

pub fn query(fields: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish()
}

pub fn json(url: &str, headers: &[(&str, &str)]) -> Result<Value, ureq::Error> {
    let request = headers.iter().fold(AGENT.get(url), |request, (name, value)| request.header(*name, *value));
    request.call()?.body_mut().read_json()
}

pub fn bytes(url: &str) -> Result<Vec<u8>, ureq::Error> {
    AGENT.get(url).call()?.body_mut().with_config().limit(LARGEST).read_to_vec()
}

pub fn post(url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Value, ureq::Error> {
    let request = headers.iter().fold(AGENT.post(url), |request, (name, value)| request.header(*name, *value));
    request.send_json(body)?.body_mut().read_json()
}
