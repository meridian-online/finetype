//! Each check is tested on values it must reject and values it must keep, against
//! the shipped taxonomy.

use super::super::*;
use super::vals;
use std::sync::OnceLock;

/// A classifier over the shipped taxonomy, built once: compiling its validators
/// is most of the cost of these tests.
fn classifier() -> &'static ColumnClassifier {
    static CLASSIFIER: OnceLock<ColumnClassifier> = OnceLock::new();
    CLASSIFIER.get_or_init(|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../labels");
        let mut taxonomy = Taxonomy::from_directory(dir).expect("load labels");
        taxonomy.compile_validators();
        taxonomy.compile_locale_validators();
        let mut classifier = ColumnClassifier::with_defaults(Box::new(
            crate::inference::MockClassifier::new("unknown"),
        ));
        classifier.set_taxonomy(taxonomy);
        classifier
    })
}

/// The label a column ends with when the model says `label`.
fn label_of(label: &str, header: &str, values: &[&str]) -> String {
    classifier()
        .compose_from_sense(header, &vals(values), label, 0.95)
        .unwrap()
        .label
}

fn check(label: &str, rejects: &[(&str, &[&str], &str)], keeps: &[(&str, &[&str])]) {
    for (header, values, expected) in rejects {
        let got = label_of(label, header, values);
        assert_eq!(&got, expected, "{header}: {values:?}");
    }
    for (header, values) in keeps {
        assert_eq!(
            label_of(label, header, values),
            label,
            "{header}: {values:?}"
        );
    }
}

const PLAIN_TEXT: &str = "representation.text.plain_text";
const WORD: &str = "representation.text.word";
const ID: &str = "representation.identifier.alphanumeric_id";
const INTEGER: &str = "representation.numeric.integer_number";

#[test]
fn a_full_address_needs_a_number_or_parts() {
    check(
        "geography.address.full_address",
        &[
            (
                "name",
                &["Goroka Airport", "Nadzab Airport", "Lowell Field"],
                PLAIN_TEXT,
            ),
            (
                "place",
                &[
                    "31 km NW of Rincón, Puerto Rico",
                    "47 km NW of Valparaíso, Chile",
                    "South Sandwich Islands region",
                ],
                PLAIN_TEXT,
            ),
            (
                "place",
                &[
                    "5km NE of The Geysers, California",
                    "10mi S of Reno, Nevada",
                    "2.5km W of Cobb, California",
                ],
                PLAIN_TEXT,
            ),
            (
                "street",
                &["EAGLE WAY", "PASTON ROAD", "CHURCH LANE"],
                PLAIN_TEXT,
            ),
            ("coord_id", &["15_77227420", "2_32884931", "X_46654699"], ID),
        ],
        &[
            (
                "location",
                &[
                    "123 Main Street, New York, NY 10001",
                    "789 Rue de Rivoli, 75004 Paris",
                    "Hyde Park, London",
                ],
            ),
            (
                "location",
                &["10B Mill Road", "221b Baker Street", "5 King Street"],
            ),
            (
                "location",
                &["東京都千代田区丸の内", "大阪市北区梅田", "京都市中京区"],
            ),
        ],
    );
}

#[test]
fn a_postal_code_fits_some_country() {
    check(
        "geography.address.postal_code",
        &[
            ("ident", &["00AA", "1TX7", "CFE7", "42NY"], ID),
            ("code", &["F10/10", "M54/50", "J45/909", "E11/9"], ID),
        ],
        &[
            ("area", &["DN31 2NG", "BR3 5LE", "LS28 5ED"]),
            ("area", &["10001", "73102-5805", "94102"]),
            // A ZIP code column with gaps, stored as decimals.
            ("area", &["26250.0", "26062.0", "25177.0"]),
        ],
    );
}

#[test]
fn a_city_is_listed_or_headed_as_one() {
    check(
        "geography.location.city",
        &[
            (
                "neighborhood",
                &[
                    "South of Market",
                    "Pacific Heights",
                    "Inner Sunset",
                    "Nob Hill",
                ],
                PLAIN_TEXT,
            ),
            ("property_type", &["Apartment", "House", "Loft"], WORD),
            (
                "STRUCTURE_ID",
                &[
                    "WB.DATA360:DS(1.4)",
                    "WB.DATA360:DS(1.4)",
                    "WB.DATA360:DS(1.4)",
                ],
                ID,
            ),
        ],
        &[
            ("place", &["Paris", "Houston", "Toronto", "Copmanhurst"]),
            ("place", &["基隆市", "彰化縣", "新北市"]),
            // Villages no list holds, kept by the header.
            ("locality", &["QUARRINGTON", "WEXHAM", "BIRDBROOK"]),
            ("homeTown", &["Quarrington", "Wexham", "Birdbrook"]),
            // One small town repeated says nothing either way.
            ("place", &["Wexham", "Wexham", "Wexham"]),
        ],
    );
}

#[test]
fn a_header_word_is_not_found_inside_another() {
    for header in ["simplicity", "publicity", "ethnicity"] {
        assert_eq!(
            label_of(
                "geography.location.city",
                header,
                &["low", "medium", "high"]
            ),
            WORD
        );
    }
}

#[test]
fn a_country_is_a_country_name() {
    check(
        "geography.location.country",
        &[
            (
                "UNIT_MEASURE_LABEL",
                &["Percentage", "Persons", "Percentage"],
                WORD,
            ),
            ("policy", &["strict", "strict", "strict"], WORD),
            ("place", &["Paris", "Houston", "Toronto"], WORD),
            ("tag", &["ABX", "QRS", "TUV"], WORD),
            ("land_use", &["Forest", "Urban", "Pasture"], WORD),
        ],
        &[
            ("origin", &["France", "Japan", "Brazil"]),
            ("origin", &["USA", "U.K.", "UAE"]),
            ("origin", &["Egypt, Arab Rep.", "Korea, Rep.", "Norway"]),
            ("Land", &["Deutschland", "Frankreich", "Spanien"]),
            // Names in another language, kept by the header.
            ("toCountry", &["Deutschland", "Frankreich", "Spanien"]),
        ],
    );
}

#[test]
fn a_region_is_not_a_network_code_or_a_repeated_word() {
    check(
        "geography.location.region",
        &[
            (
                "net",
                &["pr", "us", "ak", "nc", "ci", "tx", "nm", "uu", "hv", "ok"],
                WORD,
            ),
            ("type", &["earthquake", "earthquake", "earthquake"], WORD),
        ],
        &[
            ("area", &["Bavaria", "Bavaria", "Bavaria"]),
            // An autonomous region no list spells this way, kept by the header.
            ("REGIONE", &["P.A. Bolzano", "P.A. Bolzano", "P.A. Bolzano"]),
            (
                "area",
                &["ST JOHNS COUNTY", "ST JOHNS COUNTY", "ST JOHNS COUNTY"],
            ),
            (
                "buyer",
                &[
                    "London Borough of Barnet",
                    "London Borough of Barnet",
                    "London Borough of Barnet",
                ],
            ),
        ],
    );
}

#[test]
fn a_geohash_uses_only_the_geohash_alphabet() {
    check(
        "geography.coordinate.geohash",
        &[(
            "id",
            &["us7000sqx9", "us7000spql", "us7000sqr1", "ak0262xbcd"],
            ID,
        )],
        &[
            ("cell", &["9q8yyk8yuv", "u4pruydqqvj", "dr5ru7c02wnm"]),
            // A quarter shorter than most, which the stricter detector skips.
            ("cell", &["9q8", "u4pruydq", "dr5ru7c02wnm", "gcpvj0"]),
        ],
    );
}

#[test]
fn a_vat_number_starts_with_a_member_state() {
    check(
        "identity.government.eu_vat",
        &[("nct_id", &["NCT01510080", "NCT02990039", "NCT01272557"], ID)],
        &[("vat", &["DE123456789", "EL123456789", "XI123456789"])],
    );
}

#[test]
fn a_species_is_not_a_person() {
    check(
        "identity.person.full_name",
        &[(
            "target_organism",
            &[
                "Escherichia coli",
                "Escherichia coli",
                "Gorilla beringei graueri",
            ],
            PLAIN_TEXT,
        )],
        &[
            (
                "author",
                &["Ludwig van Beethoven", "María García", "Bao Nguyen"],
            ),
            ("author", &["john smith", "norma fisher", "susan levy"]),
        ],
    );
}

#[test]
fn a_blood_type_is_more_than_a_and_b() {
    check(
        "identity.person.blood_type",
        &[("ppd_category_type", &["A", "B", "A", "A"], WORD)],
        &[
            ("group", &["A+", "B-", "O+"]),
            ("group", &["A", "B", "O", "AB"]),
        ],
    );
}

#[test]
fn a_month_name_has_letters() {
    check(
        "datetime.component.month_name",
        &[(
            "District 04 Estimate",
            &["723377", "39985", "46094"],
            INTEGER,
        )],
        &[("month", &["January", "février", "März"])],
    );
}

#[test]
fn the_fallback_keeps_leading_zeros_and_reads_a_vocabulary_as_words() {
    let label = "geography.address.full_address";
    assert_eq!(
        label_of(label, "district", &["82766", "11163", "03364"]),
        "representation.identifier.numeric_code"
    );
    let bases = ["per Annum", "per Day", "per Annum", "per Hour", "per Annum"];
    assert_eq!(label_of(label, "pay_basis", &bases), WORD);
}

#[test]
fn repeated_numbers_fall_back_to_numbers() {
    let month = "datetime.component.month_name";
    let repeated = ["10", "20", "10", "20", "10", "30"];
    assert_eq!(label_of(month, "estimate", &repeated), INTEGER);
    let address = "geography.address.full_address";
    let codes = ["03364", "11163", "03364", "11163", "03364"];
    assert_eq!(
        label_of(address, "district", &codes),
        "representation.identifier.numeric_code"
    );
}

#[test]
fn a_column_without_a_header_is_checked_too() {
    let trials = ["NCT01510080", "NCT02990039", "NCT01272557"];
    assert_eq!(label_of("identity.government.eu_vat", "", &trials), ID);
    let region = "geography.location.region";
    let events = ["earthquake", "explosion", "quarry blast"];
    assert!(!label_of(region, "", &events).starts_with("geography."));
    for regions in [["Bavaria", "Saxony", "Hesse"], ["CA", "NV", "TX"]] {
        assert_eq!(label_of(region, "", &regions), region);
    }
    let countries = ["France", "Japan", "Brazil"];
    let country = "geography.location.country";
    assert_eq!(label_of(country, "", &countries), country);
}

#[test]
fn places_in_their_own_language_are_kept_and_other_words_are_not() {
    let city = "geography.location.city";
    let country = "geography.location.country";
    let region = "geography.location.region";
    let held = [
        "DE", "FR", "ES", "IT", "NL", "PL", "RU", "JA", "ZH", "KO", "AR",
    ];
    for locale in held {
        let countries = finetype_core::locale_data::countries(locale);
        assert_eq!(label_of(country, "", countries), country, "{locale}");
        let states = finetype_core::locale_data::states(locale);
        for header in ["", "area"] {
            assert_eq!(label_of(region, header, states), region, "{locale}");
        }
        let cities = finetype_core::locale_data::cities(locale);
        assert_eq!(label_of(city, "", cities), city, "{locale}");
    }
    // Hindi has cities only.
    let hindi = finetype_core::locale_data::cities("HI");
    assert_eq!(label_of(city, "", hindi), city);
    assert_eq!(label_of(region, "", &["東京都"; 3]), region);
    assert_eq!(label_of(region, "", &["강원도"; 3]), region);
    for unlisted in [
        ["青森県", "岩手県", "秋田県"],
        ["贵州省", "甘肃省", "青海省"],
        ["Томская область", "Омская область", "Пермский край"],
    ] {
        for header in ["", "area", "都道府県"] {
            assert_eq!(label_of(region, header, &unlisted), region);
        }
        assert_ne!(label_of(city, "", &unlisted), city);
    }
    assert_eq!(label_of(region, "direction", &["南", "西", "北"]), WORD);
    assert_eq!(label_of(city, "", &["基隆市", "彰化縣", "嘉義市"]), city);
    // Fur colours, departments and reasons for taking an animal in.
    let colours = ["黑色", "白色", "黃色"];
    assert_eq!(label_of(city, "毛色", &colours), WORD);
    let departments = ["경제학과", "인문학부", "심리학전공"];
    assert_eq!(label_of(country, "학과", &departments), WORD);
    let reasons = ["陳情案", "民眾拾獲", "飼主不擬飼養"];
    assert_eq!(label_of(country, "進所原因", &reasons), WORD);
}

#[test]
fn country_codes_without_a_header_stay_geographic() {
    for label in ["geography.location.country", "geography.location.region"] {
        let two = ["FR", "DE", "JP", "BR"];
        assert_eq!(label_of(label, "", &two), "geography.location.country_code");
        let three = ["FRA", "DEU", "JPN", "BRA"];
        assert_eq!(
            label_of(label, "", &three),
            "geography.location.country_code_alpha3"
        );
        assert_eq!(label_of(label, "", &["ABX", "QRS", "TUV"]), WORD);
        // Four of these five are also country codes.
        let states = ["CA", "PA", "IL", "GA", "TX"];
        assert_eq!(
            label_of(label, "", &states),
            "geography.location.state_code"
        );
    }
}

#[test]
fn a_region_under_a_joined_header_is_kept() {
    let region = "geography.location.region";
    assert_eq!(
        label_of(region, "RegionName", &["East Midlands"; 3]),
        region
    );
    let ids = [
        "FINANCIAL_REGION~US",
        "FINANCIAL_REGION~EUROPE",
        "FINANCIAL_REGION~ASIA",
    ];
    assert_eq!(label_of(region, "regionId", &ids), WORD);
}

#[test]
fn a_distance_is_read_however_its_number_is_written() {
    let address = "geography.address.full_address";
    let distances = [
        "1,200 km SE of Easter Island",
        "10-15 km N of Reno",
        "1/2 mi S of Cobb",
        "~5 km W of Hilo",
    ];
    assert_eq!(label_of(address, "place", &distances), PLAIN_TEXT);
    let streets = ["5-7 King Street", "10B Mill Road", "12/4 High Street"];
    assert_eq!(label_of(address, "location", &streets), address);
}

#[test]
fn a_postal_code_may_be_typed_in_lower_case() {
    let postal = "geography.address.postal_code";
    let codes = ["sw1a 1aa", "ec1v 9bd", "bn1 1ae"];
    assert_eq!(label_of(postal, "postcode", &codes), postal);
}

#[test]
fn a_boolean_has_two_states() {
    check(
        "representation.boolean.terms",
        &[(
            "leave_status",
            &["ACTIVE", "ACTIVE", "ACTIVE", "CEASED", "ON LEAVE"],
            WORD,
        )],
        &[
            ("answer", &["yes", "no", "yes", "unknown", "N/A"]),
            ("answer", &["active", "inactive", "active"]),
        ],
    );
}

#[test]
fn web_addresses_called_a_qualified_name_are_web_addresses() {
    assert_eq!(
        label_of(
            "technology.code.qualified_name",
            "home_link",
            &[
                "https://www.nghs.com/locations/lumpkin",
                "http://airparknorth.net/?page_id=6",
                "https://pgcsoaring.org/gliderport.cfm",
            ],
        ),
        "technology.internet.url"
    );
    let names = [
        "com.example.app.Main",
        "org.apache.spark.Core",
        "java.util.List",
    ];
    assert_eq!(
        label_of("technology.code.qualified_name", "class", &names),
        "technology.code.qualified_name"
    );
}
