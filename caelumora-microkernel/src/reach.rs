//! Whom an interface may be handed to: how far code is trusted, the roles of each trust, and the
//! reach over both.

/// How far code is trusted, which decides what it may link, build and name.
///
/// The program gives it with the plugin it lists; nothing a plugin declares changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// What decides, and acts in whose name a request is made.
    Platform,
    /// What runs the agents, trusted for its honesty alone: it decides nothing, and what it
    /// provides reaches the agent side alone, and of the platform only the collectors that admit
    /// it.
    AgentSide,
}

/// What a client is, beside its trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The owner of one subject, made once for the process.
    Service,
    /// What carries the program to its users.
    Frontend,
}

/// Who asks for an interface: a role of a trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Client {
    pub trust: Trust,
    pub role: Role,
}

impl Client {
    /// A service of the platform.
    pub const SERVICE: Self = Self { trust: Trust::Platform, role: Role::Service };
    /// A frontend of the platform.
    pub const FRONTEND: Self = Self { trust: Trust::Platform, role: Role::Frontend };
    /// A service of the agent side.
    pub const AGENT_SIDE_SERVICE: Self = Self { trust: Trust::AgentSide, role: Role::Service };

    /// The bit a `Reach` admits the client by.
    const fn bit(self) -> u8 {
        match (self.trust, self.role) {
            (Trust::Platform, Role::Service) => 1,
            (Trust::Platform, Role::Frontend) => 1 << 1,
            (Trust::AgentSide, Role::Service) => 1 << 2,
            (Trust::AgentSide, Role::Frontend) => 1 << 3,
        }
    }
}

/// The clients an interface may be handed to, each a role of a trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reach(u8);

impl Reach {
    /// Reaches the services of the platform.
    pub const SERVICES: Self = Self::of(Trust::Platform, &[Role::Service]);
    /// Reaches the services of the agent side.
    pub const AGENT_SIDE: Self = Self::of(Trust::AgentSide, &[Role::Service]);

    /// The roles given, of one trust.
    pub const fn of(trust: Trust, roles: &[Role]) -> Self {
        let mut admitted = 0;
        let mut next = 0;
        while next < roles.len() {
            admitted |= Client { trust, role: roles[next] }.bit();
            next += 1;
        }
        Self(admitted)
    }
}

/// Whether `reach` admits `client`.
pub(crate) const fn admits(reach: Reach, client: Client) -> bool {
    reach.0 & client.bit() != 0
}

/// Whether `reach` admits a client of another trust than `trust`.
pub(crate) const fn reaches_beyond(reach: Reach, trust: Trust) -> bool {
    let own = Reach::of(trust, &[Role::Service, Role::Frontend]);
    reach.0 & !own.0 != 0
}
