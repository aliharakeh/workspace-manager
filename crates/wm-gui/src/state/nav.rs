//! `Nav` (`use-route.ts`): the current [`Route`] with back/forward history.

use gpui::{Context, EventEmitter};

use crate::route::{HOME_ROUTE, Route};

/// Emitted when the route changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteChanged(pub Route);

pub struct Nav {
    route: Route,
    history: Vec<Route>,
    index: usize,
}

impl EventEmitter<RouteChanged> for Nav {}

impl Default for Nav {
    fn default() -> Self {
        Self::new(HOME_ROUTE)
    }
}

impl Nav {
    pub fn new(start: Route) -> Self {
        Self {
            route: start,
            history: vec![start],
            index: 0,
        }
    }

    pub fn route(&self) -> Route {
        self.route
    }

    /// Goes to `route`. The same route is a no-op; otherwise it is pushed
    /// onto the history, dropping any forward entries.
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        if route == self.route {
            return;
        }
        self.history.truncate(self.index + 1);
        self.history.push(route);
        self.index = self.history.len() - 1;
        self.set(route, cx);
    }

    /// Replaces the current history entry (used when normalizing a route
    /// that points at something that no longer exists).
    pub fn replace(&mut self, route: Route, cx: &mut Context<Self>) {
        if route == self.route {
            return;
        }
        self.history[self.index] = route;
        self.set(route, cx);
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.history.len()
    }

    pub fn back(&mut self, cx: &mut Context<Self>) {
        if self.can_go_back() {
            self.index -= 1;
            self.set(self.history[self.index], cx);
        }
    }

    pub fn forward(&mut self, cx: &mut Context<Self>) {
        if self.can_go_forward() {
            self.index += 1;
            self.set(self.history[self.index], cx);
        }
    }

    fn set(&mut self, route: Route, cx: &mut Context<Self>) {
        self.route = route;
        cx.emit(RouteChanged(route));
        cx.notify();
    }
}
