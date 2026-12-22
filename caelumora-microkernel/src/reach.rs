//! Whom an interface may be handed to: the circles code is trusted in, the roles within a circle,
//! and the reach over both.

/// How far code is trusted, which decides what it may link, build and name.
///
/// The program gives it with the plugin it lists; nothing a plugin declares changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Circle {
    /// What decides, and acts in whose name a request is made.
    Platform,
}

/// What a client is within its circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The owner of one subject, made once for the process.
    Service,
    /// What carries the program to its users.
    Frontend,
}

/// Who asks for an interface: a role within a circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Client {
    pub circle: Circle,
    pub role: Role,
}

impl Client {
    /// A service of the platform.
    pub const SERVICE: Self = Self { circle: Circle::Platform, role: Role::Service };
    /// A frontend of the platform.
    pub const FRONTEND: Self = Self { circle: Circle::Platform, role: Role::Frontend };

    /// The bit a `Reach` admits the client by.
    const fn bit(self) -> u8 {
        match (self.circle, self.role) {
            (Circle::Platform, Role::Service) => 1,
            (Circle::Platform, Role::Frontend) => 1 << 1,
        }
    }
}

/// The clients an interface may be handed to, each a role within a circle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reach(u8);

impl Reach {
    /// Reaches the services of the platform.
    pub const SERVICES: Self = Self::of(Circle::Platform, &[Role::Service]);

    /// The roles given, within one circle.
    pub const fn of(circle: Circle, roles: &[Role]) -> Self {
        let mut admitted = 0;
        let mut next = 0;
        while next < roles.len() {
            admitted |= Client { circle, role: roles[next] }.bit();
            next += 1;
        }
        Self(admitted)
    }
}

/// Whether `reach` admits `client`.
pub(crate) const fn admits(reach: Reach, client: Client) -> bool {
    reach.0 & client.bit() != 0
}
