//! Why a Recall abstained, for the operator's log. The reasons are a closed set of fixed words, so
//! they carry nothing about the query or the memories. They are not part of the wire contract:
//! `PrivacyFiltered` tells that something about a forgotten person matched.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbstainReason {
    EmptyQuery,
    /// No generator found anything.
    NoCandidates,
    /// Memories matched, but none is about the entity the call is scoped to.
    EntityScopedEmpty,
    /// The query is a label or phrase, and no memory has its words or, without a verifier, its meaning.
    LabelLexicalMiss,
    /// The verifier read the candidates and none answers the question.
    VerifierAbstain,
    /// Everything that matched is about a person the agent was told to forget.
    PrivacyFiltered,
    /// Something was found, but the budget had no room for it or the call left memories out.
    NotDelivered,
}

impl AbstainReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmptyQuery => "empty_query",
            Self::NoCandidates => "no_candidates",
            Self::EntityScopedEmpty => "entity_scoped_empty",
            Self::LabelLexicalMiss => "label_lexical_miss",
            Self::VerifierAbstain => "verifier_abstain",
            Self::PrivacyFiltered => "privacy_filtered",
            Self::NotDelivered => "not_delivered",
        }
    }

    /// The reason for an empty answer. `decided` is what the decision gave, if it abstained;
    /// `hidden` says that the privacy filter removed candidates.
    pub(super) fn of(query: &str, decided: Option<Self>, hidden: bool) -> Self {
        match decided {
            _ if query.trim().is_empty() => Self::EmptyQuery,
            Some(Self::NoCandidates) if hidden => Self::PrivacyFiltered,
            Some(reason) => reason,
            None => Self::NotDelivered,
        }
    }
}
