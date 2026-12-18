//! The circles code is trusted in, the roles a client plays within its circle, and the reach an
//! interface declares over both.

use std::fmt;

/// How far code is trusted - what it may link, build and name; the program gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Circle {
    /// What decides and carries out, in whose name a request is made: its services, procedures,
    /// frontends and components.
    Platform,
    /// What the agent side brings, its services and components: it asks, and is trusted with its
    /// honesty alone.
    Agent,
}

/// What a client is within its circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A service: one subject's, built once for the process.
    Service,
    /// What carries out procedures across the objects of other services.
    Procedure,
    /// A frontend of the program: the REST server, the terminal.
    Frontend,
    /// A component, built per owner of the kinds a plugin registers, in the plugin's circle.
    Component,
}

impl Circle {
    /// Whether a client of the role can be of the circle: the platform has every role, the agent
    /// side its services and components - no procedure, no frontend.
    pub(crate) const fn has(self, role: Role) -> bool {
        match self {
            Circle::Platform => true,
            Circle::Agent => matches!(role, Role::Service | Role::Component),
        }
    }
}

impl fmt::Display for Circle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// A client as the microkernel wires it: of a role, within a circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Client {
    pub(crate) circle: Circle,
    pub(crate) role: Role,
}

impl Client {
    /// A client of the role within the circle.
    pub(crate) const fn new(circle: Circle, role: Role) -> Client {
        Client { circle, role }
    }
}

/// The roles of each circle an interface may be handed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach(u8);

/// Every role, in the order of its bits within a circle.
const ROLES: [Role; 4] = [Role::Service, Role::Procedure, Role::Frontend, Role::Component];

const fn bit(circle: Circle, role: Role) -> u8 {
    1 << (circle as u8 * ROLES.len() as u8 + role as u8)
}

impl Reach {
    /// The reach of a facet: whoever asks it of its own graph.
    pub(crate) const ANY: Reach = Reach(u8::MAX);

    /// The roles given, within one circle.
    ///
    /// # Panics
    /// Where the circle has no client of a role given - the agent side no procedure and no
    /// frontend -, so that a reach declared as a constant fails to compile:
    ///
    /// ```compile_fail,E0080
    /// use microkernel::{Circle, Reach, Role};
    ///
    /// const R: Reach = Reach::of(Circle::Agent, &[Role::Frontend]);
    /// ```
    pub const fn of(circle: Circle, roles: &[Role]) -> Reach {
        let mut bits = 0;
        let mut i = 0;
        while i < roles.len() {
            assert!(circle.has(roles[i]), "the circle has no client of the role");
            bits |= bit(circle, roles[i]);
            i += 1;
        }
        Reach(bits)
    }

    /// Every role the circle has.
    pub const fn circle(circle: Circle) -> Reach {
        let mut bits = 0;
        let mut i = 0;
        while i < ROLES.len() {
            if circle.has(ROLES[i]) {
                bits |= bit(circle, ROLES[i]);
            }
            i += 1;
        }
        Reach(bits)
    }

    /// What either reach admits.
    pub const fn and(self, other: Reach) -> Reach {
        Reach(self.0 | other.0)
    }

    /// Whether a client of the role in the circle may be handed the interface.
    pub(crate) fn admits(&self, circle: Circle, role: Role) -> bool {
        self.0 & bit(circle, role) != 0
    }

    /// Whether every client this reach admits the other admits too.
    pub(crate) fn within(&self, other: Reach) -> bool {
        self.0 & !other.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reach_admits_the_roles_of_its_circles_alone() {
        let reach = Reach::of(Circle::Platform, &[Role::Service]).and(Reach::circle(Circle::Agent));
        assert!(reach.admits(Circle::Platform, Role::Service));
        assert!(!reach.admits(Circle::Platform, Role::Frontend));
        assert!(reach.admits(Circle::Agent, Role::Component));
        assert!(!Reach::circle(Circle::Platform).admits(Circle::Agent, Role::Component));
        assert!(Reach::of(Circle::Agent, &[Role::Component]).within(Reach::circle(Circle::Agent)));
    }

    #[test]
    fn a_circle_reaches_the_roles_it_has_alone() {
        assert!(!Reach::circle(Circle::Agent).admits(Circle::Agent, Role::Procedure));
        assert!(!Reach::circle(Circle::Agent).admits(Circle::Agent, Role::Frontend));
        let agent_side = Reach::of(Circle::Agent, &[Role::Service, Role::Component]);
        assert_eq!(Reach::circle(Circle::Agent), agent_side);
        assert!(Reach::circle(Circle::Platform).admits(Circle::Platform, Role::Procedure));
    }
}
