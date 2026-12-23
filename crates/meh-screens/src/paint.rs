use crate::view::Side;

pub const FADED: f32 = 0.25;
pub const RING: f32 = 13.;
const RIPPLE: f32 = 16.;
const POINTER: f32 = 22. / 24.;
const TIP: Side = (2., 2.);
const ARROW: [Side; 4] = [TIP, (9., 19.5), (11.7, 11.7), (19.5, 9.)];

pub fn arrow((x, y): Side) -> Vec<Side> {
    let corner =
        |(across, down): Side| (x + (across - TIP.0) * POINTER, y + (down - TIP.1) * POINTER);
    ARROW.map(corner).to_vec()
}

pub fn ripples(done: f32) -> f32 {
    RIPPLE * (0.25 + done)
}
