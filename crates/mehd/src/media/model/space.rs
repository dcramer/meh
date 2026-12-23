pub type Point = [f32; 3];
pub type Turn = [f32; 4];

pub fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn less(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn one_long(a: Point) -> Point {
    let long = dot(a, a).sqrt();
    match long > 0. {
        true => a.map(|side| side / long),
        false => a,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 16]);

impl Matrix {
    pub const NONE: Self = Self([0.; 16]);
    pub const STILL: Self = Self([
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ]);

    pub fn placed(to: Point, [x, y, z, w]: Turn, size: Point) -> Self {
        let [wide, tall, deep] = size;
        Self([
            (1. - 2. * (y * y + z * z)) * wide,
            2. * (x * y + z * w) * wide,
            2. * (x * z - y * w) * wide,
            0.,
            2. * (x * y - z * w) * tall,
            (1. - 2. * (x * x + z * z)) * tall,
            2. * (y * z + x * w) * tall,
            0.,
            2. * (x * z + y * w) * deep,
            2. * (y * z - x * w) * deep,
            (1. - 2. * (x * x + y * y)) * deep,
            0.,
            to[0],
            to[1],
            to[2],
            1.,
        ])
    }

    pub fn of(self, inner: Self) -> Self {
        let cell = |at: usize| {
            let (column, row) = (at / 4 * 4, at % 4);
            (0..4)
                .map(|i| self.0[i * 4 + row] * inner.0[column + i])
                .sum()
        };
        Self(std::array::from_fn(cell))
    }

    pub fn adds(&mut self, other: Self, part: f32) {
        for (its, more) in self.0.iter_mut().zip(other.0) {
            *its += more * part;
        }
    }

    pub fn point(&self, at: Point) -> Point {
        let way = self.way(at);
        std::array::from_fn(|row| way[row] + self.0[12 + row])
    }

    pub fn way(&self, [x, y, z]: Point) -> Point {
        let m = &self.0;
        std::array::from_fn(|row| m[row] * x + m[4 + row] * y + m[8 + row] * z)
    }

    pub fn is_mirrored(&self) -> bool {
        let m = &self.0;
        let [x, y, z] = [0, 4, 8].map(|at| [m[at], m[at + 1], m[at + 2]]);
        dot(cross(x, y), z) < 0.
    }
}
