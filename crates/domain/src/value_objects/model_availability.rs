#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelAvailability {
    Available,
    Unavailable { reason: String },
}

impl ModelAvailability {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available)
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Available => None,
            Self::Unavailable { reason } => Some(reason),
        }
    }
}

#[cfg(test)]
mod model_availability_tests {
    use super::ModelAvailability;

    #[test]
    fn unavailable_models_expose_the_reason() {
        let availability = ModelAvailability::Unavailable {
            reason: "missing shard 2".to_owned(),
        };

        assert!(!availability.is_available());
        assert_eq!(availability.reason(), Some("missing shard 2"));
    }
}
