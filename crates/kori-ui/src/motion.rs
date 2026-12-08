/// Interruptible physical spring using Apple's (damping_ratio, response) parameterization.
/// Preserves current value and velocity whenever the target changes mid-flight.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub pos_eps: f32,
    pub vel_eps: f32,
}

impl Spring {
    pub fn new(initial: f32, damping_ratio: f32, response_secs: f32) -> Self {
        let mut s = Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 1.0,
            damping: 1.0,
            pos_eps: 0.002,
            vel_eps: 0.02,
        };
        s.configure(damping_ratio, response_secs);
        s
    }

    /// Spring configured for DIP / pixel coordinates so sub-pixel settling never keeps frames awake.
    pub fn new_px(initial: f32, damping_ratio: f32, response_secs: f32) -> Self {
        let mut s = Self::new(initial, damping_ratio, response_secs);
        s.pos_eps = 0.25;
        s.vel_eps = 1.0;
        s
    }

    pub fn configure(&mut self, damping_ratio: f32, response_secs: f32) {
        let r = response_secs.max(0.03);
        let omega = 2.0 * std::f32::consts::PI / r;
        self.stiffness = omega * omega;
        self.damping = 2.0 * damping_ratio.max(0.2) * omega;
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < self.pos_eps && self.velocity.abs() < self.vel_eps
    }

    /// Advances the spring by `dt` seconds using small fixed substeps for unconditional stability.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let clamped_dt = dt.clamp(0.0005, 0.05);
        let substeps = ((clamped_dt / (1.0 / 240.0)).ceil() as u32).clamp(1, 16);
        let h = clamped_dt / substeps as f32;

        for _ in 0..substeps {
            let disp = self.value - self.target;
            let accel = -self.stiffness * disp - self.damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }
}
