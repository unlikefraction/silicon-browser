"""Known proxy locations (countries + Bright Data city tokens).

Mirror of the picker dataset in Glass' console (apps/glass/static/glass/app.js).
Used to validate ``proxy`` locations so a token that Bright Data has no peers
for (e.g. ``in-una`` or the misspelling ``bangalore``) is caught up front
instead of silently breaking a session. City tokens are Bright Data's GeoIP
names (lowercase, no spaces) — e.g. Bangalore is ``bengaluru``.
"""

from __future__ import annotations

# ISO 3166-1 alpha-2 -> display name.
GEO_COUNTRIES: dict[str, str] = {
    "ae": "United Arab Emirates", "ar": "Argentina", "at": "Austria", "au": "Australia",
    "be": "Belgium", "bd": "Bangladesh", "bg": "Bulgaria", "br": "Brazil", "ca": "Canada",
    "ch": "Switzerland", "cl": "Chile", "cn": "China", "co": "Colombia", "cz": "Czechia",
    "de": "Germany", "dk": "Denmark", "eg": "Egypt", "es": "Spain", "fi": "Finland",
    "fr": "France", "gb": "United Kingdom", "gr": "Greece", "hk": "Hong Kong", "hr": "Croatia",
    "hu": "Hungary", "id": "Indonesia", "ie": "Ireland", "il": "Israel", "in": "India",
    "iq": "Iraq", "it": "Italy", "jp": "Japan", "ke": "Kenya", "kr": "South Korea",
    "kw": "Kuwait", "lk": "Sri Lanka", "lt": "Lithuania", "lu": "Luxembourg", "lv": "Latvia",
    "ma": "Morocco", "mx": "Mexico", "my": "Malaysia", "ng": "Nigeria", "nl": "Netherlands",
    "no": "Norway", "nz": "New Zealand", "pe": "Peru", "ph": "Philippines", "pk": "Pakistan",
    "pl": "Poland", "pt": "Portugal", "qa": "Qatar", "ro": "Romania", "rs": "Serbia",
    "sa": "Saudi Arabia", "se": "Sweden", "sg": "Singapore", "sk": "Slovakia", "th": "Thailand",
    "tr": "Turkey", "tw": "Taiwan", "ua": "Ukraine", "us": "United States", "vn": "Vietnam",
    "za": "South Africa",
}

# ISO2 -> curated Bright Data city tokens. Not exhaustive; country-only always
# works, and `--any-city` bypasses this list for a city known to have peers.
GEO_CITIES: dict[str, list[str]] = {
    "ae": ["dubai", "abudhabi", "sharjah"],
    "au": ["sydney", "melbourne", "brisbane", "perth", "adelaide"],
    "br": ["saopaulo", "riodejaneiro", "brasilia", "belohorizonte", "curitiba"],
    "ca": ["toronto", "montreal", "vancouver", "calgary", "ottawa", "edmonton"],
    "ch": ["zurich", "geneva", "basel", "bern"],
    "cn": ["beijing", "shanghai", "guangzhou", "shenzhen", "chengdu"],
    "de": ["berlin", "munich", "frankfurt", "hamburg", "cologne", "stuttgart", "dusseldorf"],
    "es": ["madrid", "barcelona", "valencia", "seville", "malaga"],
    "fr": ["paris", "marseille", "lyon", "toulouse", "nice", "bordeaux"],
    "gb": ["london", "manchester", "birmingham", "leeds", "glasgow", "liverpool", "edinburgh"],
    "hk": ["hongkong"],
    "id": ["jakarta", "surabaya", "bandung", "medan"],
    "in": ["mumbai", "delhi", "bengaluru", "hyderabad", "chennai", "kolkata", "pune", "ahmedabad", "jaipur"],
    "it": ["rome", "milan", "naples", "turin", "florence"],
    "jp": ["tokyo", "osaka", "yokohama", "nagoya", "sapporo", "fukuoka"],
    "kr": ["seoul", "busan", "incheon"],
    "mx": ["mexicocity", "guadalajara", "monterrey", "puebla"],
    "my": ["kualalumpur", "georgetown", "johorbahru"],
    "ng": ["lagos", "abuja", "kano"],
    "nl": ["amsterdam", "rotterdam", "thehague", "utrecht", "eindhoven"],
    "ph": ["manila", "quezoncity", "cebucity", "davao"],
    "pk": ["karachi", "lahore", "islamabad", "rawalpindi"],
    "pl": ["warsaw", "krakow", "wroclaw", "gdansk", "poznan"],
    "sa": ["riyadh", "jeddah", "mecca", "dammam"],
    "se": ["stockholm", "gothenburg", "malmo"],
    "sg": ["singapore"],
    "th": ["bangkok", "chiangmai", "phuket"],
    "tr": ["istanbul", "ankara", "izmir", "antalya"],
    "tw": ["taipei", "kaohsiung", "taichung"],
    "us": ["newyork", "losangeles", "chicago", "houston", "phoenix", "philadelphia",
           "sanantonio", "sandiego", "dallas", "sanjose", "austin", "seattle",
           "denver", "boston", "atlanta", "miami", "washington", "sanfrancisco",
           "lasvegas", "portland"],
    "vn": ["hanoi", "hochiminhcity", "danang"],
    "za": ["johannesburg", "capetown", "durban", "pretoria"],
}


def is_country(code: str) -> bool:
    return code in GEO_COUNTRIES


def country_name(code: str) -> str:
    return GEO_COUNTRIES.get(code, code)


def known_cities(code: str) -> list[str]:
    return GEO_CITIES.get(code, [])
