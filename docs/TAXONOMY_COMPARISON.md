# Taxonomy Comparison: FineType vs External Type Systems

FineType's taxonomy of 265 types classifies data by **format**: the character-level structure of values. External systems such as schema.org, Wikidata, and GitTables classify data by **semantics**: what the data represents in a domain model.

This guide compares FineType to those three systems so you can judge what FineType detects directly, what falls outside format detection, and where the two approaches complement each other.

## Philosophical Differences

| Dimension | FineType | schema.org | Wikidata Properties | GitTables Annotations |
|---|---|---|---|---|
| **Classifies by** | Format (character patterns) | Semantic meaning | Entity relationships | Semantic column role |
| **Question answered** | "How is this value structured?" | "What does this value represent in web content?" | "What property of an entity is this?" | "What semantic type best describes this column?" |
| **Scope** | Individual values or columns | Structured web data (JSON-LD, Microdata) | Knowledge graph triples | CSV table columns |
| **Granularity** | 265 leaf types in 7 domains | ~800 types + ~1,400 properties | ~10,000+ properties | 59 schema.org + 122 DBpedia labels |
| **Overlap with FineType** | N/A | ~15 direct format matches | ~10 direct format matches | ~12 format-detectable types |

### The key distinction

FineType answers: *"This string `192.168.1.1` has the format of an IPv4 address."*

schema.org answers: *"This field represents a contact point's IP address within a web service."*

Wikidata answers: *"This is property P2699 (URL) of entity Q42 (Douglas Adams)."*

GitTables answers: *"This column in a CSV table semantically represents IP addresses."*

**FineType is format-first.** A column of person names and a column of author names share the same value format, so FineType identifies both as `identity.person.full_name`. Distinguishing "author" from "name" is semantic context that belongs to the table schema or domain ontology, not the value format.

## Comparison Tables

### FineType to schema.org

Types where FineType has a direct or close equivalent in schema.org:

| FineType Type | schema.org Equivalent | Match Quality | Notes |
|---|---|---|---|
| `identity.person.email` | `schema:email` | Direct | Both identify email format |
| `identity.person.full_name` | `schema:name` | Close | schema.org `name` is broader (includes organisation names) |
| `identity.person.gender` | `schema:gender` | Direct | FineType also has `gender_code` |
| `geography.address.postal_code` | `schema:postalCode` | Direct | FineType detects format; schema.org describes semantics |
| `geography.location.country` | `schema:Country` | Close | FineType detects country name strings |
| `geography.location.state_code` | `schema:State` | Close | FineType detects state and province codes; names are `geography.location.region` |
| `geography.location.city` | `schema:City` | Close | FineType detects city name strings |
| `technology.internet.url` | `schema:URL` | Direct | Both identify URL format |
| `datetime.date.*` | `schema:dateIssued`, `schema:purchaseDate` | Partial | FineType distinguishes 12+ date formats; schema.org has one `Date` type |
| `datetime.timestamp.*` | `schema:startTime`, `schema:endTime`, `schema:Time` | Partial | FineType distinguishes ISO 8601, RFC 3339, Unix epochs, and related forms |
| `finance.payment.credit_card_number` | `schema:identifier` (broad) | Loose | schema.org has no specific credit card type |
| `representation.numeric.percentage` | `schema:value` (broad) | Loose | schema.org does not distinguish numeric formats |
| `representation.numeric.decimal_number` | `schema:price`, `schema:depth`, `schema:height`, `schema:width` | Semantic gap | FineType sees format (decimal); schema.org sees meaning (price, height) |
| `representation.text.plain_text` | `schema:Text`, `schema:description` | Loose | FineType detects text format; schema.org describes role |
| `technology.code.doi` | None | No match | schema.org has no DOI type |
| `identity.commerce.isbn` | None | No match | schema.org has no ISBN type (uses `identifier`) |

**schema.org types with no FineType equivalent:**

| schema.org Type | Why FineType Cannot Detect It |
|---|---|
| `schema:author` | Semantic role: same format as any person name |
| `schema:category` | Semantic role: format varies (any string) |
| `schema:Product` | Entity type: no distinctive format |
| `schema:Event` | Entity type: no distinctive format |
| `schema:Rating` | Semantic role: looks like a number to FineType |
| `schema:Role` | Semantic role: format varies |
| `schema:status` | Semantic role: any string value |
| `schema:description` | Semantic role: FineType sees it as `plain_text` |
| `schema:comment` | Semantic role: FineType sees it as `plain_text` |
| `schema:Action` | Entity type: no distinctive format |
| `schema:manufacturer` | Semantic role: same format as any organisation name |
| `schema:serialNumber` | Format varies by manufacturer |
| `schema:orderNumber` | Format varies by system |

### FineType to Wikidata properties

Wikidata properties describe relationships between entities. Some carry format constraints that align with FineType types:

| FineType Type | Wikidata Property | Property ID | Match Quality |
|---|---|---|---|
| `identity.person.email` | email address | P968 | Direct |
| `technology.internet.url` | official website | P856 | Direct |
| `geography.coordinate.latitude` | coordinate location (lat) | P625 | Direct |
| `geography.coordinate.longitude` | coordinate location (lon) | P625 | Direct |
| `technology.code.doi` | DOI | P356 | Direct |
| `identity.commerce.isbn` | ISBN-13 / ISBN-10 | P212 / P957 | Direct |
| `identity.commerce.issn` | ISSN | P236 | Direct |
| `finance.securities.isin` | ISIN | P946 | Direct |
| `identity.person.phone_number` | phone number | P1329 | Direct |
| `technology.internet.ip_v4` | IPv4 address | None | No Wikidata property |
| `technology.internet.ip_v6` | IPv6 address | None | No Wikidata property |
| `technology.internet.mac_address` | None | None | No Wikidata property |
| `representation.identifier.uuid` | None | None | No Wikidata property |
| `identity.person.gender` | sex or gender | P21 | Semantic gap: Wikidata uses entity links, not format |
| `geography.location.country` | country | P17 | Semantic gap: Wikidata uses entity IDs (`Q30`), not names |
| `datetime.component.year` | inception / date of birth | P571 / P569 | Partial: Wikidata uses full dates, not bare years |

Wikidata's overlap with FineType is strongest on **identifiers with standardised formats** (DOI, ISBN, ISSN, ISIN). For semantic properties such as gender or country, Wikidata stores entity links rather than raw strings.

### FineType to GitTables column annotations

GitTables provides column-level semantic annotations from both schema.org (59 types) and DBpedia (122 types). Because GitTables mixes format-level labels with purely semantic labels, mapping between the two defines what an automated format classifier can score on.

#### Format-detectable types

These GitTables annotations correspond to distinctive value formats (per-label figures below are from the early GitTables evaluation snapshot in [`eval/gittables/REPORT.md`](../eval/gittables/REPORT.md); current headline accuracy is tracked on the human-verified gold corpus in the [README](../README.md)):

| GitTables Label | Source | FineType Mapping | Early Snapshot Accuracy |
|---|---|---|---|
| `url` | schema.org | `technology.internet.url` | 89.7% |
| `created` | DBpedia | `datetime.timestamp.*` | 100% |
| `date` | DBpedia | `datetime.date.*` | 88.2% |
| `country` | schema.org | `geography.location.country` | 100% |
| `state` | schema.org | `geography.location.*` | 90.0% |
| `name` / `author` | Both | `identity.person.*` | 80 to 85% |
| `gender` | Both | `identity.person.gender` | 100% |
| `postal code` / `zip code` | Both | `geography.address.postal_code` | Variable |
| `email` | schema.org | `identity.person.email` | Limited data |
| `issn` | DBpedia | `identity.commerce.issn` | Limited data |
| `year` | DBpedia | `datetime.component.year` | 28.4% (column-mode) |
| `percentage` | DBpedia | `representation.numeric.percentage` | Variable |

#### Semantic-only types (no format signal)

These GitTables labels describe meaning rather than format, so a format classifier maps them to generic types:

| GitTables Label | Source | Why Not Detectable | FineType Sees Instead |
|---|---|---|---|
| `description` / `abstract` | Both | Free text with no format pattern | `representation.text.plain_text` |
| `comment` / `note` | Both | Free text | `representation.text.plain_text` |
| `category` / `class` / `type` | Both | Arbitrary strings | `representation.text.word` |
| `rank` / `order` | Both | Numbers with semantic meaning | `representation.numeric.integer_number` |
| `species` / `genus` | DBpedia | Domain vocabulary | `representation.text.word` |
| `rating` / `score` | Both | Numbers with semantic meaning | `representation.numeric.decimal_number` |
| `price` / `cost` | Both | Numbers with currency context | `representation.numeric.decimal_number` |
| `height` / `weight` / `depth` / `width` | Both | Numbers with unit context | `representation.numeric.decimal_number` |
| `duration` | Both | Mixed formats (seconds, `HH:MM:SS`, prose) | Mixed |
| `status` | Both | Arbitrary strings | `representation.text.word` |
| `role` / `title` | Both | Person or job names | `identity.person.*` or `representation.text.*` |
| `product` / `manufacturer` | Both | Entity names | `representation.text.*` |
| `project` / `series` | Both | Arbitrary labels | `representation.text.*` |
| `language` | Both | Language names or codes | `representation.text.word` (or `technology.code.locale_code` for BCP 47 codes) |

#### Boundary types (partially detectable)

Types where format gives a partial signal without settling the semantic label:

| GitTables Label | Source | FineType Potential | Challenge |
|---|---|---|---|
| `id` / `identifier` | Both | `representation.identifier.increment` (if sequential) | IDs can take any format |
| `serial number` | schema.org | Pattern-dependent | Varies by manufacturer |
| `file format` / `content type` | Both | `representation.file.mime_type` (if MIME) | Sometimes free text |
| `version` | Both | `technology.development.version` | Many numbering schemes exist |
| `color` | schema.org | `representation.format.color_hex` (if hex) | Also RGB or named colours |
| `start date` / `end date` | Both | `datetime.date.*` or `datetime.timestamp.*` | Dates are detectable, start/end roles are not |
| `address` | DBpedia | Partial via components | Full addresses vary widely |

## Types Unique to FineType

FineType covers format-specific types that semantic ontologies leave collapsed:

| Domain | FineType Types | Why External Systems Omit Them |
|---|---|---|
| **Network** | `ip_v4`, `ip_v6`, `mac_address`, `hostname`, `ip_v4_with_port`, `user_agent` | schema.org and Wikidata model network concepts at the entity level |
| **Cryptographic** | `uuid`, `hash`, `token_urlsafe`, `jwt` | Infrastructure formats rather than semantic concepts |
| **DateTime formats** | 95 types in the `datetime` domain: `iso_8601`, `rfc_3339`, `rfc_2822`, `mdy_slash`, `dmy_slash`, `dmy_short_slash`, and others | External systems collapse these to one `Date` or `DateTime` type |
| **Container formats** | `json`, `json_array`, `csv`, `query_string` | External systems describe payload meaning, not serialisation format |
| **Scientific** | `dna_sequence`, `rna_sequence`, `protein_sequence` | Specialised formats outside general ontologies |
| **Financial identifiers** | `isin`, `cusip`, `sedol`, `swift_bic`, `lei` | Wikidata covers a subset (ISIN, ISSN); schema.org covers none |

Together, the 95 datetime, 30 technology and 17 container types have no equivalent in semantic type systems because FineType answers "how should this column be validated and parsed?" rather than "what entity does this column represent?".

## Scope Boundaries and Design Decisions

### How borderline semantic concepts are handled

- **Bounded categorical domains (`category`, `status`, `type`):** FineType retired `representation.discrete.categorical` as a leaf type in v0.6.36. Instead, `finetype profile` emits an orthogonal `x-finetype-enum` bounded-domain property alongside whatever semantic type the column holds (while low-cardinality plain words type as `representation.text.word`).
- **Ages (`identity.person.age`):** Removed in v0.5.2. Bare integers carry no format signal beyond `representation.numeric.integer_number`.
- **Language and locale tags:** Shipped as `technology.code.locale_code` (IETF BCP 47 / RFC 5646, whose primary subtag is ISO 639, such as `en`, `en-US`, `zh-Hant-TW`). Free-text language names stay `representation.text.word`.

### Permanent semantic gaps

These require domain understanding rather than format detection and stay out of scope for FineType's taxonomy:

- **Entity types:** product, event, school, company, manufacturer
- **Relational roles:** author, parent, producer, members, speaker
- **Domain concepts:** species, genus, formula, technique, training
- **Subjective labels:** comment, note, description, abstract

Keeping those semantic roles out of the format taxonomy keeps validation rules precise and casts safe. Semantic classification belongs to downstream tools such as ontologies, knowledge graphs, or column-level language models.

## Practical Implications

### When to use FineType

- **Data ingestion:** Detect column formats for safe `CAST()` and `TRY_CAST()` expressions.
- **Schema inference:** Assign DuckDB broad types to untyped CSV or Parquet files.
- **Data quality:** Validate that values conform to expected formats and check digits.
- **ETL pipelines:** Route columns to format-specific parsers.

### When to use schema.org, Wikidata, or knowledge graphs

- **Semantic search:** Find all "author" columns regardless of string format.
- **Data integration:** Match columns across datasets by business meaning.
- **Knowledge enrichment:** Link string values to canonical entity IDs.
- **Content understanding:** Classify what a column represents rather than how it is formatted.

### Combining both

Use FineType for format detection and a semantic schema for column roles:

1. FineType classifies the column as `identity.person.full_name` (format: person name strings).
2. The column header `"author"` maps to `schema:author` (semantics: this column lists authors).
3. Together: the column holds person-name strings representing authors.

FineType's multi-branch model already feeds the column header through a learned embedding branch alongside value features, using header context to disambiguate format-ambiguous columns without conflating semantic role with value format.

## References

- [FineType Taxonomy](../labels/): Full YAML definitions for all 265 types.
- [GitTables Benchmark](https://zenodo.org/record/5706316): 1M+ tables with schema.org and DBpedia annotations.
- [schema.org Full Hierarchy](https://schema.org/docs/full.html): Complete schema.org type system.
- [Wikidata Property Constraints](https://www.wikidata.org/wiki/Help:Property_constraints_portal): Property format expectations.
- [GitTables Evaluation Report](../eval/gittables/REPORT.md): FineType's early GitTables evaluation snapshot.
