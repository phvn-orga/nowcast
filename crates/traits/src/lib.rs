//! Traits between modules, each with an in-memory fake in [`fake`].
//!
//! Who owns what:
//!
//! - The [`Router`] owns flows and subscriptions: it counts the subscribers of
//!   each flow, keeps its bounded history, and signals when a flow has no subscriber
//!   left. It never starts or stops a brick.
//! - The [`Supervisor`] owns bricks: it decides to start or stop one, maps a
//!   subscription to a flow and makes it in the router, and feeds what bricks
//!   publish into the router.
//! - [`Discovery`] owns the declarations of bricks and client kinds.
//! - [`Identity`] maps a connection to its anchor process.
//! - [`Sessions`] maps an anchor to the session it declared.

mod anchor;
mod brick;
mod discovery;
pub mod fake;
mod identity;
mod peer;
mod router;
mod sessions;
mod supervisor;
// The system's types, chosen here once (see `nowcast_platform`).
#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nowcast supports Linux and Windows");
#[cfg(any(target_os = "linux", windows))]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod sys;

pub use anchor::{Anchor, AnchorId};
pub use brick::{BrickConnection, BrickLauncher, BrickProcess};
pub use discovery::{
    BrickDeclaration, ClientKind, Discovery, DiscoveryChange, SubscriptionKind, TypeDeclaration,
};
pub use identity::Identity;
pub use peer::PeerSocket;
pub use router::{FLOW_HISTORY, FlowSummary, History, Router, UnknownFlow, UnknownSubscription};
pub use sessions::Sessions;
pub use supervisor::{
    BrickState, BrickSummary, BrickUnavailable, InputError, ResolveError, Resolved, Supervisor,
};
