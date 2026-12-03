//! Model enumerations: integers in storage (storage §7.4), words on the wire (the generated
//! `agentmemory.v1` enums). The mapping lives only here (storage §4).

use agent_memory_proto::v1 as wire;

macro_rules! model_enum {
    ($(#[$m:meta])* $name:ident : $wire:ident { $($v:ident = $int:expr => $w:ident),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($v),+ }
        impl $name {
            /// The storage integer (storage §7.4).
            pub fn as_int(self) -> i64 { match self { $(Self::$v => $int),+ } }
            pub fn from_int(i: i64) -> Option<Self> { match i { $($int => Some(Self::$v),)+ _ => None } }
            /// The wire enum number.
            pub fn to_wire(self) -> i32 { match self { $(Self::$v => wire::$wire::$w as i32),+ } }
            pub fn from_wire(n: i32) -> Option<Self> {
                match wire::$wire::try_from(n).ok()? { $(wire::$wire::$w => Some(Self::$v),)+ _ => None }
            }
            /// The AMP-JSON word.
            pub fn word(self) -> &'static str {
                match self { $(Self::$v => model_enum!(@word $w)),+ }
            }
        }
    };
    (@word $w:ident) => { crate::model::enums::snake(stringify!($w)) };
}

/// `NearMiss` → `near_miss` (static words for the variants used here).
pub(crate) fn snake(camel: &'static str) -> &'static str {
    match camel {
        "Agent" => "agent",
        "Admin" => "admin",
        "System" => "system",
        "Person" => "person",
        "External" => "external",
        "Rule" => "rule",
        "Fact" => "fact",
        "Preference" => "preference",
        "Heuristic" => "heuristic",
        "Proposed" => "proposed",
        "Staged" => "staged",
        "Active" => "active",
        "Probation" => "probation",
        "Suspect" => "suspect",
        "Retired" => "retired",
        "Received" => "received",
        "Encoded" => "encoded",
        "Appraised" => "appraised",
        "Linked" => "linked",
        "Consolidated" => "consolidated",
        "Hot" => "hot",
        "Warm" => "warm",
        "Cold" => "cold",
        "Normal" => "normal",
        "Personal" => "personal",
        "Retracted" => "retracted",
        "Aborted" => "aborted",
        "Evicted" => "evicted",
        "Deprecated" => "deprecated",
        "Rewritten" => "rewritten",
        "Merged" => "merged",
        "Forbid" => "forbid",
        "Require" => "require",
        "Always" => "always",
        "OnMatch" => "on_match",
        _ => "unknown",
    }
}

model_enum! {
    /// Trust of content (architecture §2.2). Storage: 0 admin 1 system 2 person 3 agent 4 external.
    Trust: Trust { Admin = 0 => Admin, System = 1 => System, Person = 2 => Person, Agent = 3 => Agent, External = 4 => External }
}

impl Trust {
    /// Rank: admin > system > person > agent > external (wire numbers are not ranks).
    pub fn rank(self) -> u8 {
        4 - self.as_int() as u8
    }

    /// Architecture §2.2 rule 2: a writer may supersede or retract a memory only if its trust is
    /// at least the memory's; `external` writers supersede nothing.
    pub fn may_supersede(self, target: Trust) -> bool {
        self != Trust::External && self.rank() >= target.rank()
    }
}

model_enum! {
    /// What a statement is (storage: 1 heuristic 2 preference 3 fact 4 rule).
    Authority: Authority { Heuristic = 1 => Heuristic, Preference = 2 => Preference, Fact = 3 => Fact, Rule = 4 => Rule }
}

model_enum! {
    /// Status (storage: 0 proposed 1 staged 2 active 3 probation 4 suspect 5 retired).
    Status: Status { Proposed = 0 => Proposed, Staged = 1 => Staged, Active = 2 => Active, Probation = 3 => Probation, Suspect = 4 => Suspect, Retired = 5 => Retired }
}

model_enum! {
    /// Pipeline stage (storage: 0 received ... 4 consolidated).
    Stage: Stage { Received = 0 => Received, Encoded = 1 => Encoded, Appraised = 2 => Appraised, Linked = 3 => Linked, Consolidated = 4 => Consolidated }
}

impl Stage {
    pub fn next(self) -> Option<Stage> {
        Stage::from_int(self.as_int() + 1)
    }
}

model_enum! {
    /// Accessibility tier (storage: 0 hot 1 warm 2 cold).
    Tier: Tier { Hot = 0 => Hot, Warm = 1 => Warm, Cold = 2 => Cold }
}

model_enum! {
    Sensitivity: Sensitivity { Normal = 0 => Normal, Personal = 1 => Personal }
}

model_enum! {
    RetiredReason: RetiredReason { Retracted = 1 => Retracted, Aborted = 2 => Aborted, Evicted = 3 => Evicted, Deprecated = 4 => Deprecated, Rewritten = 5 => Rewritten, Merged = 6 => Merged }
}

model_enum! {
    /// Rule polarity (storage: -1 forbid, 1 require).
    Polarity: Polarity { Forbid = -1 => Forbid, Require = 1 => Require }
}

model_enum! {
    RuleScope: RuleScope { Always = 1 => Always, OnMatch = 2 => OnMatch }
}

/// The storage kind of a memory (storage: 1 world 2 experience 3 opinion 4 observation 5 procedure).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoredKind {
    World = 1,
    Experience = 2,
    Opinion = 3,
    Observation = 4,
    Procedure = 5,
}

/// The agent-facing kind (`MemoryKind`): `fact`, `event`, `lesson`, `preference`, `observation`,
/// and `rule` (output only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Fact,
    Event,
    Lesson,
    Preference,
    Observation,
    Rule,
}

impl Kind {
    pub fn from_wire(n: i32) -> Option<Kind> {
        Some(match wire::MemoryKind::try_from(n).ok()? {
            wire::MemoryKind::Fact => Kind::Fact,
            wire::MemoryKind::Event => Kind::Event,
            wire::MemoryKind::Lesson => Kind::Lesson,
            wire::MemoryKind::Preference => Kind::Preference,
            wire::MemoryKind::Observation => Kind::Observation,
            wire::MemoryKind::Rule => Kind::Rule,
            wire::MemoryKind::Unspecified => return None,
        })
    }

    pub fn to_wire(self) -> i32 {
        (match self {
            Kind::Fact => wire::MemoryKind::Fact,
            Kind::Event => wire::MemoryKind::Event,
            Kind::Lesson => wire::MemoryKind::Lesson,
            Kind::Preference => wire::MemoryKind::Preference,
            Kind::Observation => wire::MemoryKind::Observation,
            Kind::Rule => wire::MemoryKind::Rule,
        }) as i32
    }

    /// The `group_by kind` key and the CLI word.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Fact => "fact",
            Kind::Event => "event",
            Kind::Lesson => "lesson",
            Kind::Preference => "preference",
            Kind::Observation => "observation",
            Kind::Rule => "rule",
        }
    }

    /// interfaces §8.1: fact → fact/world, event → fact/experience, lesson → heuristic/procedure,
    /// preference → preference/opinion, observation → fact/observation; rule → rule/world.
    pub fn authority_and_stored(self) -> (Authority, StoredKind) {
        match self {
            Kind::Fact => (Authority::Fact, StoredKind::World),
            Kind::Event => (Authority::Fact, StoredKind::Experience),
            Kind::Lesson => (Authority::Heuristic, StoredKind::Procedure),
            Kind::Preference => (Authority::Preference, StoredKind::Opinion),
            Kind::Observation => (Authority::Fact, StoredKind::Observation),
            Kind::Rule => (Authority::Rule, StoredKind::World),
        }
    }

    /// The inverse of [`Kind::authority_and_stored`].
    pub fn of(authority: Authority, stored: StoredKind) -> Kind {
        match (authority, stored) {
            (Authority::Rule, _) => Kind::Rule,
            (_, StoredKind::Experience) => Kind::Event,
            (_, StoredKind::Procedure) => Kind::Lesson,
            (_, StoredKind::Opinion) => Kind::Preference,
            (_, StoredKind::Observation) => Kind::Observation,
            (_, StoredKind::World) => Kind::Fact,
        }
    }

    /// Authority grade of evaluation §3 (lesson 1, preference 2, fact, event or observation 3).
    pub fn grade(self) -> u8 {
        match self {
            Kind::Lesson => 1,
            Kind::Preference => 2,
            _ => 3,
        }
    }
}

/// The class (storage §7.4's generated column): rule; procedural for heuristics; episodic for
/// experience and observation; semantic otherwise.
pub fn class_of(authority: Authority, stored: StoredKind) -> wire::MemoryClass {
    match (authority, stored) {
        (Authority::Rule, _) => wire::MemoryClass::Rule,
        (Authority::Heuristic, _) => wire::MemoryClass::Procedural,
        (_, StoredKind::Experience | StoredKind::Observation) => wire::MemoryClass::Episodic,
        _ => wire::MemoryClass::Semantic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_rank_and_supersede() {
        assert!(Trust::Admin.rank() > Trust::System.rank());
        assert!(Trust::System.rank() > Trust::Person.rank());
        assert!(Trust::Person.rank() > Trust::Agent.rank());
        assert!(Trust::Agent.may_supersede(Trust::Agent));
        assert!(!Trust::Agent.may_supersede(Trust::System));
        assert!(!Trust::External.may_supersede(Trust::External));
        assert_eq!(Trust::from_wire(wire::Trust::Person as i32), Some(Trust::Person));
        assert_eq!(Trust::Person.word(), "person");
        assert_eq!(RuleScope::OnMatch.word(), "on_match");
    }

    #[test]
    fn kinds_round_trip() {
        for k in [
            Kind::Fact,
            Kind::Event,
            Kind::Lesson,
            Kind::Preference,
            Kind::Observation,
            Kind::Rule,
        ] {
            let (a, s) = k.authority_and_stored();
            assert_eq!(Kind::of(a, s), k);
            assert_eq!(Kind::from_wire(k.to_wire()), Some(k));
        }
        assert_eq!(class_of(Authority::Fact, StoredKind::Experience), wire::MemoryClass::Episodic);
    }
}
