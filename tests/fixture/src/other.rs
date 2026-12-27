// Types come from lib.rs here: a field, an alias and a function.
use crate::{age, Event, Stamp};

fn far(e: &Event, s: Stamp) -> String {
    let _ = format!("{}", e.at); //~ display
    let _ = format!("{:?}", e.at);
    let _ = format!("{}", e.timeout.as_secs());
    let _ = format!("{}", age(s));
    s.to_string() //~ display
}

struct NotChrono;
impl NotChrono {
    fn format(&self, _: &str) {}
    fn go(&self) {
        self.format("no percent sign");
        self.timestamp();
    }
}
