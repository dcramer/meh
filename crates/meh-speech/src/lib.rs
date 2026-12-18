mod ear;
mod picked;
mod rate;

pub use ear::Ear;
pub use picked::{Picked, pass_on};

use meh_proto::speech::{Heard, Trouble};

pub enum Sound {
    Part(Vec<f32>),
    End,
}

pub fn without_words(samples: &[f32]) -> Option<Heard> {
    let is_silent = samples.iter().all(|sample| *sample == 0.0);
    match (samples.is_empty(), is_silent) {
        (true, _) => Some(Heard::Text(String::new())),
        (_, true) => Some(Heard::Failed(Trouble::OnlySilence)),
        _ => None,
    }
}
