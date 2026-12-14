//! Bind-time DuckDB logical type tree for native in-place profiling.
//!
//! During `bind`, `finetype_profile` and `finetype_detail` inspect argument 0's
//! concrete DuckDB logical type and compile it into an immutable [`BoundSchema`].
//! Every node receives a dense `node_id` (for per-node non-null observation
//! counters), and every model-classified leaf receives a dense `slot` index
//! (for its independent Algorithm R reservoir).
//!
//! Traversal is bounded at [`MAX_NESTED_DEPTH`] (16) and [`MAX_LEAF_SLOTS`]
//! (256); any subtree past either limit becomes [`TypeNodeKind::Truncated`] at
//! bind time so `update` and `combine` never exceed bounded memory or stack.

use crate::capi::OwnedType;
use finetype_duckdb_sys::*;

/// Maximum recursive container nesting depth before truncation.
pub const MAX_NESTED_DEPTH: usize = 16;

/// Maximum distinct model-classified leaf reservoirs per column.
pub const MAX_LEAF_SLOTS: usize = 256;

/// Immutable bind data attached to a bound `finetype_profile` / `finetype_detail`
/// call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundSchema {
    pub root: TypeNode,
    /// Number of model-classified leaf reservoirs (`0..leaf_count`).
    pub leaf_count: usize,
    /// Total nodes in `root` (`0..node_count`), each with a non-null counter.
    pub node_count: usize,
}

/// Scalar leaf types fed to `ColumnClassifier` after native vector decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelLeafKind {
    Varchar,
    Json,
    Enum(Vec<String>),
    TinyInt,
    SmallInt,
    Int,
    BigInt,
    UTinyInt,
    USmallInt,
    UInt,
    UBigInt,
    HugeInt,
    UHugeInt,
    Float,
    Double,
    Decimal { width: u8, scale: u8 },
    BigNum,
}

/// Unambiguous DuckDB physical types mapped directly from their logical type
/// without text decoding or ML inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectLeafKind {
    Date,
    Time,
    TimeNs,
    TimeTz,
    Timestamp,
    TimestampS,
    TimestampMs,
    TimestampNs,
    TimestampTz,
    TimestampTzNs,
    Interval,
    Uuid,
    Boolean,
    Geometry,
    SqlNull,
    Blob,
    Bit,
}

impl DirectLeafKind {
    /// FineType taxonomy label for this direct-mapped DuckDB logical type.
    pub fn label(self) -> &'static str {
        match self {
            Self::Date => "datetime.date.iso",
            Self::Time | Self::TimeTz => "datetime.time.hms_24h",
            Self::TimeNs => "datetime.time.iso",
            Self::Timestamp | Self::TimestampS => "datetime.timestamp.sql_standard",
            Self::TimestampMs => "datetime.timestamp.sql_milliseconds",
            Self::TimestampNs => "datetime.timestamp.sql_microseconds",
            Self::TimestampTz | Self::TimestampTzNs => "datetime.timestamp.pg_short_offset",
            Self::Interval => "datetime.duration.iso_8601",
            Self::Uuid => "representation.identifier.uuid",
            Self::Boolean => "representation.boolean.terms",
            Self::Geometry => "geography.format.geometry",
            Self::SqlNull | Self::Blob | Self::Bit => "unknown",
        }
    }

    /// Confidence emitted for this direct-mapped type (`1.0` for known types,
    /// `0.0` for `SQLNULL`, `BLOB`, and `BIT`).
    pub fn confidence(self) -> f64 {
        match self {
            Self::SqlNull | Self::Blob | Self::Bit => 0.0,
            _ => 1.0,
        }
    }

    /// Whether vector rows must be checked via `vector_get_value` +
    /// `value_is_null` instead of `vector_get_view` (DuckDB 2.0.1 exposes no
    /// committed view layout for `GEOMETRY`).
    pub fn uses_value_api(self) -> bool {
        matches!(self, Self::Geometry)
    }

    /// The `duckdb_type` reported for this leaf. Literal `SQLNULL` normalises
    /// to `"VARCHAR"` to match existing all-null handling; every other type
    /// preserves DuckDB's formatted logical type text.
    pub fn duckdb_type_text(self, logical_text: &str) -> String {
        match self {
            Self::SqlNull => "VARCHAR".to_string(),
            _ => logical_text.to_string(),
        }
    }
}

/// One field of a `STRUCT` or unnamed `TUPLE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructField {
    /// Field name, or positional string `"0"`, `"1"`, ... for an unnamed `TUPLE`.
    pub name: String,
    /// True for unnamed `TUPLE` fields (never forwarded as a classifier header hint).
    pub is_positional: bool,
    pub node: TypeNode,
}

/// One member of a DuckDB `UNION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnionMember {
    pub name: String,
    pub node: TypeNode,
}

/// Structural kind of one node in [`BoundSchema`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeNodeKind {
    ModelLeaf {
        slot: usize,
        kind: ModelLeafKind,
    },
    DirectLeaf {
        kind: DirectLeafKind,
    },
    Struct {
        is_tuple: bool,
        has_xml_text: bool,
        fields: Vec<StructField>,
    },
    List {
        element: Box<TypeNode>,
    },
    Array {
        array_size: usize,
        element: Box<TypeNode>,
    },
    Map {
        keys: Box<TypeNode>,
        values: Box<TypeNode>,
    },
    Union {
        members: Vec<UnionMember>,
    },
    Variant,
    Truncated {
        label: &'static str,
        /// `true` emits confidence `1.0` (depth-truncated container); `false`
        /// emits `0.0` (slot-capped or unrecognised leaf). Stored as `bool`
        /// rather than `f64` so `TypeNodeKind` derives `Eq`.
        confident: bool,
        uses_value_api: bool,
    },
}

/// One node in the bound DuckDB logical type tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeNode {
    pub node_id: usize,
    pub duckdb_type: String,
    pub kind: TypeNodeKind,
}

impl TypeNode {
    /// Top-level container label when this node is a container or truncated
    /// container, or `None` for scalar leaves.
    pub fn container_label(&self) -> Option<&'static str> {
        match &self.kind {
            TypeNodeKind::Struct { .. } => Some("container.object.struct"),
            TypeNodeKind::List { .. } | TypeNodeKind::Array { .. } => Some("container.array.list"),
            TypeNodeKind::Map { .. } => Some("container.key_value.map"),
            TypeNodeKind::Union { .. } => Some("container.object.union"),
            TypeNodeKind::Variant => Some("container.object.variant"),
            _ => None,
        }
    }
}

pub(crate) type NamedChild<C> = (Option<String>, C);

/// Abstract logical-type view used by [`build_from_descriptor`] so every bind
/// rule, XML `#text` detector, and truncation bound can be unit-tested in pure
/// Rust without a live DuckDB handle.
pub(crate) trait TypeDescriptor {
    type Child: TypeDescriptor;

    fn type_id(&self) -> Result<DUCKDB_V2_LOGICAL_TYPE_ID, String>;
    fn alias_or_name(&self) -> Result<String, String>;
    fn formatted_text(&self) -> Result<String, String>;
    fn decimal_width_scale(&self) -> Result<(u8, u8), String>;
    fn enum_dictionary(&self) -> Result<Vec<String>, String>;
    fn struct_fields(&self) -> Result<Vec<NamedChild<Self::Child>>, String>;
    fn list_element(&self) -> Result<Self::Child, String>;
    fn array_element_and_size(&self) -> Result<(Self::Child, usize), String>;
    fn map_key_value(&self) -> Result<(Self::Child, Self::Child), String>;
    fn union_members(&self) -> Result<Vec<(String, Self::Child)>, String>;
}

impl TypeDescriptor for OwnedType {
    type Child = OwnedType;

    fn type_id(&self) -> Result<DUCKDB_V2_LOGICAL_TYPE_ID, String> {
        self.id()
    }

    fn alias_or_name(&self) -> Result<String, String> {
        self.name()
    }

    fn formatted_text(&self) -> Result<String, String> {
        self.to_text()
    }

    fn decimal_width_scale(&self) -> Result<(u8, u8), String> {
        let (_, w_val) = self.param(0)?;
        let (_, s_val) = self.param(1)?;
        Ok((w_val.as_utinyint()?, s_val.as_utinyint()?))
    }

    fn enum_dictionary(&self) -> Result<Vec<String>, String> {
        let count = self.param_count()?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let (_, val) = self.param(i)?;
            entries.push(val.as_varchar()?);
        }
        Ok(entries)
    }

    fn struct_fields(&self) -> Result<Vec<(Option<String>, OwnedType)>, String> {
        let count = self.param_count()?;
        let mut fields = Vec::with_capacity(count);
        for i in 0..count {
            let (name, val) = self.param(i)?;
            fields.push((name, val.as_type()?));
        }
        Ok(fields)
    }

    fn list_element(&self) -> Result<OwnedType, String> {
        let (_, val) = self.param(0)?;
        val.as_type()
    }

    fn array_element_and_size(&self) -> Result<(OwnedType, usize), String> {
        let (_, elem_val) = self.param(0)?;
        let (_, size_val) = self.param(1)?;
        let raw_size = size_val.as_bigint()?;
        let size = usize::try_from(raw_size)
            .map_err(|_| format!("invalid negative ARRAY size: {raw_size}"))?;
        Ok((elem_val.as_type()?, size))
    }

    fn map_key_value(&self) -> Result<(OwnedType, OwnedType), String> {
        let (_, key_val) = self.param(0)?;
        let (_, val_val) = self.param(1)?;
        Ok((key_val.as_type()?, val_val.as_type()?))
    }

    fn union_members(&self) -> Result<Vec<(String, OwnedType)>, String> {
        let count = self.param_count()?;
        let mut members = Vec::with_capacity(count);
        for i in 0..count {
            let (name, val) = self.param(i)?;
            let member_name = name.unwrap_or_else(|| i.to_string());
            members.push((member_name, val.as_type()?));
        }
        Ok(members)
    }
}

/// Builds a [`BoundSchema`] from a DuckDB [`OwnedType`].
pub fn build_bound_schema(ty: &OwnedType) -> Result<BoundSchema, String> {
    build_from_descriptor(ty)
}

/// Builder state tracking dense node IDs and model-leaf slots.
struct Builder {
    next_node_id: usize,
    next_leaf_slot: usize,
}

impl Builder {
    fn alloc_node(&mut self) -> usize {
        let id = self.next_node_id;
        self.next_node_id += 1;
        id
    }

    fn build<D: TypeDescriptor>(&mut self, desc: &D, depth: usize) -> Result<TypeNode, String> {
        let id = desc.type_id()?;
        let text = desc.formatted_text()?;
        let node_id = self.alloc_node();

        // Direct-mapped scalar types (never allocate a reservoir slot).
        if let Some(direct) = map_direct_type(id) {
            return Ok(TypeNode {
                node_id,
                duckdb_type: direct.duckdb_type_text(&text),
                kind: TypeNodeKind::DirectLeaf { kind: direct },
            });
        }

        // VARIANT never descends into children in v1.
        if id == DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_VARIANT {
            return Ok(TypeNode {
                node_id,
                duckdb_type: text,
                kind: TypeNodeKind::Variant,
            });
        }

        // Containers: stop cleanly if depth reaches MAX_NESTED_DEPTH.
        let container_trunc = match id {
            DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_STRUCT
            | DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TUPLE => {
                Some("container.object.struct")
            }
            DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_LIST
            | DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ARRAY => {
                Some("container.array.list")
            }
            DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_MAP => {
                Some("container.key_value.map")
            }
            DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UNION => {
                Some("container.object.union")
            }
            _ => None,
        };

        if let Some(label) = container_trunc {
            if depth >= MAX_NESTED_DEPTH {
                return Ok(TypeNode {
                    node_id,
                    duckdb_type: text,
                    kind: TypeNodeKind::Truncated {
                        label,
                        confident: true,
                        uses_value_api: false,
                    },
                });
            }
            return match id {
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_STRUCT
                | DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TUPLE => {
                    let raw_fields = desc.struct_fields()?;
                    let is_tuple = id == DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TUPLE
                        || raw_fields.iter().all(|(n, _)| n.is_none());
                    let mut fields = Vec::with_capacity(raw_fields.len());
                    for (idx, (opt_name, child)) in raw_fields.into_iter().enumerate() {
                        let (name, is_positional) = match opt_name {
                            Some(n) if !is_tuple => (n, false),
                            _ => (idx.to_string(), true),
                        };
                        let child_node = self.build(&child, depth + 1)?;
                        fields.push(StructField {
                            name,
                            is_positional,
                            node: child_node,
                        });
                    }
                    let has_xml_text =
                        !is_tuple && fields.len() >= 2 && fields.iter().any(|f| f.name == "#text");
                    Ok(TypeNode {
                        node_id,
                        duckdb_type: text,
                        kind: TypeNodeKind::Struct {
                            is_tuple,
                            has_xml_text,
                            fields,
                        },
                    })
                }
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_LIST => {
                    let elem = desc.list_element()?;
                    let elem_node = self.build(&elem, depth + 1)?;
                    Ok(TypeNode {
                        node_id,
                        duckdb_type: text,
                        kind: TypeNodeKind::List {
                            element: Box::new(elem_node),
                        },
                    })
                }
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ARRAY => {
                    let (elem, array_size) = desc.array_element_and_size()?;
                    let elem_node = self.build(&elem, depth + 1)?;
                    Ok(TypeNode {
                        node_id,
                        duckdb_type: text,
                        kind: TypeNodeKind::Array {
                            array_size,
                            element: Box::new(elem_node),
                        },
                    })
                }
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_MAP => {
                    let (key_ty, val_ty) = desc.map_key_value()?;
                    let keys = self.build(&key_ty, depth + 1)?;
                    let values = self.build(&val_ty, depth + 1)?;
                    Ok(TypeNode {
                        node_id,
                        duckdb_type: text,
                        kind: TypeNodeKind::Map {
                            keys: Box::new(keys),
                            values: Box::new(values),
                        },
                    })
                }
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UNION => {
                    let raw_members = desc.union_members()?;
                    let mut members = Vec::with_capacity(raw_members.len());
                    for (name, child) in raw_members {
                        let child_node = self.build(&child, depth + 1)?;
                        members.push(UnionMember {
                            name,
                            node: child_node,
                        });
                    }
                    Ok(TypeNode {
                        node_id,
                        duckdb_type: text,
                        kind: TypeNodeKind::Union { members },
                    })
                }
                _ => unreachable!(),
            };
        }

        // Model-classified leaves: check MAX_LEAF_SLOTS before assigning a slot.
        if let Some(model_kind) = map_model_type(id, desc)? {
            if self.next_leaf_slot >= MAX_LEAF_SLOTS {
                return Ok(TypeNode {
                    node_id,
                    duckdb_type: text,
                    kind: TypeNodeKind::Truncated {
                        label: "unknown",
                        confident: false,
                        uses_value_api: false,
                    },
                });
            }
            let slot = self.next_leaf_slot;
            self.next_leaf_slot += 1;
            return Ok(TypeNode {
                node_id,
                duckdb_type: text,
                kind: TypeNodeKind::ModelLeaf {
                    slot,
                    kind: model_kind,
                },
            });
        }

        // Unrecognised future DuckDB type: degrade cleanly to unknown passthrough.
        Ok(TypeNode {
            node_id,
            duckdb_type: text,
            kind: TypeNodeKind::Truncated {
                label: "unknown",
                confident: false,
                uses_value_api: true,
            },
        })
    }
}

pub(crate) fn build_from_descriptor<D: TypeDescriptor>(desc: &D) -> Result<BoundSchema, String> {
    let mut builder = Builder {
        next_node_id: 0,
        next_leaf_slot: 0,
    };
    let root = builder.build(desc, 0)?;
    Ok(BoundSchema {
        root,
        leaf_count: builder.next_leaf_slot,
        node_count: builder.next_node_id,
    })
}

fn map_direct_type(id: DUCKDB_V2_LOGICAL_TYPE_ID) -> Option<DirectLeafKind> {
    match id {
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_DATE => Some(DirectLeafKind::Date),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME => Some(DirectLeafKind::Time),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME_NS => Some(DirectLeafKind::TimeNs),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME_TZ => Some(DirectLeafKind::TimeTz),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP => {
            Some(DirectLeafKind::Timestamp)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_SEC => {
            Some(DirectLeafKind::TimestampS)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_MS => {
            Some(DirectLeafKind::TimestampMs)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_NS => {
            Some(DirectLeafKind::TimestampNs)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_TZ => {
            Some(DirectLeafKind::TimestampTz)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_TZ_NS => {
            Some(DirectLeafKind::TimestampTzNs)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_INTERVAL => {
            Some(DirectLeafKind::Interval)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UUID => Some(DirectLeafKind::Uuid),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BOOLEAN => {
            Some(DirectLeafKind::Boolean)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_GEOMETRY => {
            Some(DirectLeafKind::Geometry)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_SQLNULL => {
            Some(DirectLeafKind::SqlNull)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BLOB => Some(DirectLeafKind::Blob),
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BIT => Some(DirectLeafKind::Bit),
        _ => None,
    }
}

fn map_model_type<D: TypeDescriptor>(
    id: DUCKDB_V2_LOGICAL_TYPE_ID,
    desc: &D,
) -> Result<Option<ModelLeafKind>, String> {
    let kind = match id {
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_VARCHAR => {
            if desc.alias_or_name()?.eq_ignore_ascii_case("JSON") {
                ModelLeafKind::Json
            } else {
                ModelLeafKind::Varchar
            }
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ENUM => {
            ModelLeafKind::Enum(desc.enum_dictionary()?)
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TINYINT => ModelLeafKind::TinyInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_SMALLINT => ModelLeafKind::SmallInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_INTEGER => ModelLeafKind::Int,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BIGINT => ModelLeafKind::BigInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UTINYINT => ModelLeafKind::UTinyInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_USMALLINT => ModelLeafKind::USmallInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UINTEGER => ModelLeafKind::UInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UBIGINT => ModelLeafKind::UBigInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_HUGEINT => ModelLeafKind::HugeInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UHUGEINT => ModelLeafKind::UHugeInt,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_FLOAT => ModelLeafKind::Float,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_DOUBLE => ModelLeafKind::Double,
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_DECIMAL => {
            let (width, scale) = desc.decimal_width_scale()?;
            ModelLeafKind::Decimal { width, scale }
        }
        DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BIGNUM => ModelLeafKind::BigNum,
        _ => return Ok(None),
    };
    Ok(Some(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    enum FakeType {
        Prim(DUCKDB_V2_LOGICAL_TYPE_ID, &'static str, &'static str),
        Decimal(u8, u8),
        Enum(Vec<&'static str>),
        Struct(bool, Vec<(Option<&'static str>, FakeType)>),
        List(Box<FakeType>),
        Array(Box<FakeType>, usize),
        Map(Box<FakeType>, Box<FakeType>),
        Union(Vec<(&'static str, FakeType)>),
    }

    impl FakeType {
        fn varchar() -> Self {
            Self::Prim(
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_VARCHAR,
                "VARCHAR",
                "VARCHAR",
            )
        }
        fn json() -> Self {
            Self::Prim(
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_VARCHAR,
                "JSON",
                "JSON",
            )
        }
        fn int() -> Self {
            Self::Prim(
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_INTEGER,
                "INTEGER",
                "INTEGER",
            )
        }
    }

    impl TypeDescriptor for FakeType {
        type Child = FakeType;

        fn type_id(&self) -> Result<DUCKDB_V2_LOGICAL_TYPE_ID, String> {
            Ok(match self {
                Self::Prim(id, _, _) => *id,
                Self::Decimal(_, _) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_DECIMAL,
                Self::Enum(_) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ENUM,
                Self::Struct(true, _) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TUPLE,
                Self::Struct(false, _) => {
                    DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_STRUCT
                }
                Self::List(_) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_LIST,
                Self::Array(_, _) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_ARRAY,
                Self::Map(_, _) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_MAP,
                Self::Union(_) => DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UNION,
            })
        }

        fn alias_or_name(&self) -> Result<String, String> {
            Ok(match self {
                Self::Prim(_, name, _) => (*name).to_string(),
                _ => String::new(),
            })
        }

        fn formatted_text(&self) -> Result<String, String> {
            Ok(match self {
                Self::Prim(_, _, text) => (*text).to_string(),
                Self::Decimal(w, s) => format!("DECIMAL({w},{s})"),
                Self::Enum(_) => "ENUM(...)".to_string(),
                Self::Struct(true, _) => "TUPLE(...)".to_string(),
                Self::Struct(false, _) => "STRUCT(...)".to_string(),
                Self::List(_) => "T[]".to_string(),
                Self::Array(_, n) => format!("T[{n}]"),
                Self::Map(_, _) => "MAP(K, V)".to_string(),
                Self::Union(_) => "UNION(...)".to_string(),
            })
        }

        fn decimal_width_scale(&self) -> Result<(u8, u8), String> {
            match self {
                Self::Decimal(w, s) => Ok((*w, *s)),
                _ => Err("not decimal".into()),
            }
        }

        fn enum_dictionary(&self) -> Result<Vec<String>, String> {
            match self {
                Self::Enum(v) => Ok(v.iter().map(|s| (*s).to_string()).collect()),
                _ => Err("not enum".into()),
            }
        }

        fn struct_fields(&self) -> Result<Vec<(Option<String>, FakeType)>, String> {
            match self {
                Self::Struct(_, fs) => Ok(fs
                    .iter()
                    .map(|(n, t)| (n.map(str::to_string), t.clone()))
                    .collect()),
                _ => Err("not struct".into()),
            }
        }

        fn list_element(&self) -> Result<FakeType, String> {
            match self {
                Self::List(t) => Ok((**t).clone()),
                _ => Err("not list".into()),
            }
        }

        fn array_element_and_size(&self) -> Result<(FakeType, usize), String> {
            match self {
                Self::Array(t, n) => Ok(((**t).clone(), *n)),
                _ => Err("not array".into()),
            }
        }

        fn map_key_value(&self) -> Result<(FakeType, FakeType), String> {
            match self {
                Self::Map(k, v) => Ok(((**k).clone(), (**v).clone())),
                _ => Err("not map".into()),
            }
        }

        fn union_members(&self) -> Result<Vec<(String, FakeType)>, String> {
            match self {
                Self::Union(ms) => Ok(ms
                    .iter()
                    .map(|(n, t)| ((*n).to_string(), t.clone()))
                    .collect()),
                _ => Err("not union".into()),
            }
        }
    }

    #[test]
    fn direct_mapped_types_match_spec_table() {
        let cases = [
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_DATE,
                "DATE",
                "datetime.date.iso",
                1.0,
                "DATE",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME,
                "TIME",
                "datetime.time.hms_24h",
                1.0,
                "TIME",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME_NS,
                "TIME_NS",
                "datetime.time.iso",
                1.0,
                "TIME_NS",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIME_TZ,
                "TIME WITH TIME ZONE",
                "datetime.time.hms_24h",
                1.0,
                "TIME WITH TIME ZONE",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP,
                "TIMESTAMP",
                "datetime.timestamp.sql_standard",
                1.0,
                "TIMESTAMP",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_SEC,
                "TIMESTAMP_S",
                "datetime.timestamp.sql_standard",
                1.0,
                "TIMESTAMP_S",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_MS,
                "TIMESTAMP_MS",
                "datetime.timestamp.sql_milliseconds",
                1.0,
                "TIMESTAMP_MS",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_NS,
                "TIMESTAMP_NS",
                "datetime.timestamp.sql_microseconds",
                1.0,
                "TIMESTAMP_NS",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_TZ,
                "TIMESTAMP WITH TIME ZONE",
                "datetime.timestamp.pg_short_offset",
                1.0,
                "TIMESTAMP WITH TIME ZONE",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_TIMESTAMP_TZ_NS,
                "TIMESTAMP_TZ_NS",
                "datetime.timestamp.pg_short_offset",
                1.0,
                "TIMESTAMP_TZ_NS",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_INTERVAL,
                "INTERVAL",
                "datetime.duration.iso_8601",
                1.0,
                "INTERVAL",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_UUID,
                "UUID",
                "representation.identifier.uuid",
                1.0,
                "UUID",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BOOLEAN,
                "BOOLEAN",
                "representation.boolean.terms",
                1.0,
                "BOOLEAN",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_GEOMETRY,
                "GEOMETRY('OGC:CRS84')",
                "geography.format.geometry",
                1.0,
                "GEOMETRY('OGC:CRS84')",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_SQLNULL,
                "\"NULL\"",
                "unknown",
                0.0,
                "VARCHAR",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BLOB,
                "BLOB",
                "unknown",
                0.0,
                "BLOB",
            ),
            (
                DUCKDB_V2_LOGICAL_TYPE_ID_DUCKDB_V2_LOGICAL_TYPE_ID_BIT,
                "BIT",
                "unknown",
                0.0,
                "BIT",
            ),
        ];

        for (id, text, want_label, want_conf, want_duckdb_type) in cases {
            let schema = build_from_descriptor(&FakeType::Prim(id, text, text)).unwrap();
            assert_eq!(schema.leaf_count, 0);
            assert_eq!(schema.node_count, 1);
            assert_eq!(schema.root.duckdb_type, want_duckdb_type);
            match schema.root.kind {
                TypeNodeKind::DirectLeaf { kind } => {
                    assert_eq!(kind.label(), want_label);
                    assert_eq!(kind.confidence(), want_conf);
                }
                other => panic!("expected DirectLeaf for {text}, got {other:?}"),
            }
        }
    }

    #[test]
    fn xml_text_tuple_and_json_alias_detected() {
        let xml_struct = FakeType::Struct(
            false,
            vec![
                (Some("#text"), FakeType::varchar()),
                (Some("@currency"), FakeType::varchar()),
            ],
        );
        let schema = build_from_descriptor(&xml_struct).unwrap();
        assert_eq!(schema.leaf_count, 2);
        assert_eq!(schema.node_count, 3);
        match schema.root.kind {
            TypeNodeKind::Struct {
                is_tuple,
                has_xml_text,
                fields,
            } => {
                assert!(!is_tuple);
                assert!(has_xml_text);
                assert_eq!(fields[0].name, "#text");
                assert!(!fields[0].is_positional);
            }
            other => panic!("expected Struct, got {other:?}"),
        }

        // Single-field #text struct does NOT trigger xml_text (no sibling attrs).
        let solo = FakeType::Struct(false, vec![(Some("#text"), FakeType::varchar())]);
        let solo_schema = build_from_descriptor(&solo).unwrap();
        match solo_schema.root.kind {
            TypeNodeKind::Struct { has_xml_text, .. } => assert!(!has_xml_text),
            other => panic!("expected Struct, got {other:?}"),
        }

        // Unnamed TUPLE gets positional keys "0", "1" with is_positional = true.
        let tuple = FakeType::Struct(
            true,
            vec![(None, FakeType::int()), (None, FakeType::json())],
        );
        let tuple_schema = build_from_descriptor(&tuple).unwrap();
        match tuple_schema.root.kind {
            TypeNodeKind::Struct {
                is_tuple,
                has_xml_text,
                fields,
            } => {
                assert!(is_tuple);
                assert!(!has_xml_text);
                assert_eq!(fields[0].name, "0");
                assert!(fields[0].is_positional);
                assert_eq!(fields[1].name, "1");
                assert!(matches!(
                    fields[1].node.kind,
                    TypeNodeKind::ModelLeaf {
                        kind: ModelLeafKind::Json,
                        ..
                    }
                ));
            }
            other => panic!("expected Tuple Struct, got {other:?}"),
        }
    }

    #[test]
    fn depth_cap_and_leaf_cap_truncate_cleanly() {
        // Nest 20 levels deep (exceeds MAX_NESTED_DEPTH = 16).
        let mut deep = FakeType::int();
        for _ in 0..20 {
            deep = FakeType::List(Box::new(deep));
        }
        let schema = build_from_descriptor(&deep).unwrap();
        assert_eq!(schema.leaf_count, 0);
        // Walk down to depth 16 and verify Truncated container node.
        let mut cur = &schema.root;
        for _ in 0..MAX_NESTED_DEPTH {
            match &cur.kind {
                TypeNodeKind::List { element } => cur = element,
                other => panic!("expected List before depth cap, got {other:?}"),
            }
        }
        assert!(matches!(
            cur.kind,
            TypeNodeKind::Truncated {
                label: "container.array.list",
                confident: true,
                ..
            }
        ));

        // Wide struct with 300 VARCHAR fields (exceeds MAX_LEAF_SLOTS = 256).
        let wide = FakeType::Struct(
            false,
            (0..300).map(|_| (Some("f"), FakeType::varchar())).collect(),
        );
        let wide_schema = build_from_descriptor(&wide).unwrap();
        assert_eq!(wide_schema.leaf_count, MAX_LEAF_SLOTS);
        match wide_schema.root.kind {
            TypeNodeKind::Struct { fields, .. } => {
                assert_eq!(fields.len(), 300);
                assert!(matches!(
                    fields[255].node.kind,
                    TypeNodeKind::ModelLeaf { slot: 255, .. }
                ));
                assert!(matches!(
                    fields[256].node.kind,
                    TypeNodeKind::Truncated {
                        label: "unknown",
                        confident: false,
                        ..
                    }
                ));
            }
            other => panic!("expected Struct, got {other:?}"),
        }
    }

    #[test]
    fn decimal_enum_array_map_and_union_build_expected_slots() {
        let composite = FakeType::Struct(
            false,
            vec![
                (Some("price"), FakeType::Decimal(10, 2)),
                (Some("status"), FakeType::Enum(vec!["open", "closed"])),
                (
                    Some("coords"),
                    FakeType::Array(Box::new(FakeType::int()), 3),
                ),
                (
                    Some("tags"),
                    FakeType::Map(Box::new(FakeType::varchar()), Box::new(FakeType::int())),
                ),
                (
                    Some("payload"),
                    FakeType::Union(vec![("num", FakeType::int()), ("txt", FakeType::varchar())]),
                ),
            ],
        );
        let schema = build_from_descriptor(&composite).unwrap();
        // Leaves: price(0), status(1), coords elem(2), tags key(3), tags val(4), payload num(5), payload txt(6).
        assert_eq!(schema.leaf_count, 7);
        match schema.root.kind {
            TypeNodeKind::Struct { fields, .. } => {
                assert!(matches!(
                    fields[0].node.kind,
                    TypeNodeKind::ModelLeaf {
                        slot: 0,
                        kind: ModelLeafKind::Decimal {
                            width: 10,
                            scale: 2
                        }
                    }
                ));
                assert!(matches!(
                    fields[1].node.kind,
                    TypeNodeKind::ModelLeaf {
                        slot: 1,
                        kind: ModelLeafKind::Enum(ref d)
                    } if d == &vec!["open".to_string(), "closed".to_string()]
                ));
                assert!(matches!(
                    fields[2].node.kind,
                    TypeNodeKind::Array { array_size: 3, .. }
                ));
                assert!(matches!(fields[3].node.kind, TypeNodeKind::Map { .. }));
                assert!(matches!(
                    fields[4].node.kind,
                    TypeNodeKind::Union { ref members } if members.len() == 2
                ));
            }
            other => panic!("expected Struct, got {other:?}"),
        }
    }
}
