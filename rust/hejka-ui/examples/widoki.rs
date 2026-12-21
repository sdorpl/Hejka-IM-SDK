//! Wypisuje przykładowe widoki jako JSON – do `hejka-view-check` i podglądu:
//! `cargo run --example widoki > /tmp/widoki.json && hejka-view-check /tmp/widoki.json`.

use hejka_ui::{Block, Button, Error, Field, Item, View};

fn main() -> Result<(), Error> {
    let list = Block::list(
        "role",
        [
            Item::new("grupa", "Obsługa").header(),
            Item::new("adm", "Administratorzy")
                .color("#e5484d")
                .badge("2")
                .opens()
                .menu(&["Edytuj", "Usuń"]),
            Item::new("spam", "Blokuj spam")
                .description("Od razu")
                .indent(1)
                .toggle(true)
                .icon("🛡"),
        ],
    )
    .filter("Szukaj ról")
    .reorder()
    .empty("Brak ról");
    let all = [
        View::new("serwer", "Serwer")
            .settings()
            .header("Mój serwer", "5 osób")
            .blocks([
                Block::section("Ogólne").group("Serwer").icon("⚙"),
                Block::fields([
                    Field::text("nazwa", "Nazwa", "Mój serwer")
                        .required()
                        .max(100)
                        .width("m"),
                    Field::select(
                        "jezyk",
                        "Język",
                        "pl",
                        &[("pl", "Polski"), ("en", "Angielski")],
                    ),
                    Field::color("kolor", "Kolor", "#3498db"),
                    Field::number("limit", "Limit osób", 10, 0, 99, 1),
                    Field::range("wiek", "Wiek", (18, 40), 13, 99),
                ])
                .save_bar(),
                Block::section("Role").badge("2"),
                list,
                Block::section("Usuń serwer").danger(),
                Block::notice(
                    "warn",
                    "Tego nie da się cofnąć.",
                    [Button::new("usun", "Usuń").danger().waits()],
                ),
            ])
            .args()?,
        View::new("rola", "Administratorzy")
            .back("Role")
            .tab(
                "Uprawnienia",
                [Block::perms(
                    "upr",
                    true,
                    &[("Ogólne", vec![("pisz", "Pisanie", "allow")])],
                )
                .filter("Szukaj")],
            )
            .tab(
                "Osoby",
                [Block::table(
                    "osoby",
                    &["Osoba", "Od"],
                    &[("ola", vec!["Ola".into(), "maj".into()])],
                )
                .row_menu(&["Usuń"])],
            )
            .args()?,
        View::new("notatki", "Notatki")
            .master_detail()
            .own_window(720, 480)
            .block(Block::list(
                "n",
                [Item::new("a", "Zakupy").opens().selected(true)],
            ))
            .detail(
                "Zakupy",
                [
                    Block::row([
                        Block::person("Ola", &[("Miasto", "Kraków")]),
                        Block::card("Treść", [Block::text("Chleb")])
                            .button(Button::new("ed", "Edytuj")),
                    ]),
                    Block::collapse(
                        "Więcej",
                        false,
                        [Block::dim("Dodano wczoraj"), Block::divider()],
                    ),
                    Block::text("").id("hist").busy(),
                ],
            )
            .args()?,
        View::new("konto", "Nowe konto")
            .wizard(&["Dane", "Gotowe"], 0)
            .block(
                Block::fields([
                    Field::text("login", "Login", "")
                        .required()
                        .placeholder("np. ola"),
                    Field::check("zap", "Pamiętaj", true),
                ])
                .inline(),
            )
            .args()?,
    ];
    println!("{}", serde_json::Value::from(all.to_vec()));
    Ok(())
}
