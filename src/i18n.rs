//! Multi-language UI localization for WheelFFB menu & HUD.
//! Supports: Auto (Windows UI language), English, Français, Español, Deutsch,
//! Polski, Português (EU), and Português (Brasil).

unsafe extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    Auto = 0,
    En = 1,
    Fr = 2,
    Es = 3,
    De = 4,
    Pl = 5,
    Pt = 6,
    PtBr = 7,
}

impl Language {
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::En,
        Self::Fr,
        Self::Es,
        Self::De,
        Self::Pl,
        Self::Pt,
        Self::PtBr,
    ];

    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => Self::En,
            2 => Self::Fr,
            3 => Self::Es,
            4 => Self::De,
            5 => Self::Pl,
            6 => Self::Pt,
            7 => Self::PtBr,
            _ => Self::Auto,
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "english" | "1" => Self::En,
            "fr" | "french" | "francais" | "français" | "2" => Self::Fr,
            "es" | "spanish" | "espanol" | "español" | "3" => Self::Es,
            "de" | "german" | "deutsch" | "4" => Self::De,
            "pl" | "polish" | "polski" | "5" => Self::Pl,
            "pt" | "portuguese" | "portugues" | "português" | "6" => Self::Pt,
            "pt-br" | "ptbr" | "br" | "brazilian" | "brasil" | "7" => Self::PtBr,
            _ => Self::Auto,
        }
    }

    pub fn ini_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::Fr => "fr",
            Self::Es => "es",
            Self::De => "de",
            Self::Pl => "pl",
            Self::Pt => "pt",
            Self::PtBr => "pt-br",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::En => "English",
            Self::Fr => "Français",
            Self::Es => "Español",
            Self::De => "Deutsch",
            Self::Pl => "Polski",
            Self::Pt => "Português",
            Self::PtBr => "Português (BR)",
        }
    }
}

pub fn detect_windows_lang() -> Language {
    let id = unsafe { GetUserDefaultUILanguage() };
    let primary = id & 0x03FF;
    let sub = (id >> 10) & 0x3F;
    match primary {
        0x0C => Language::Fr,
        0x0A => Language::Es,
        0x07 => Language::De,
        0x15 => Language::Pl,
        0x16 => {
            if sub == 0x01 {
                Language::PtBr
            } else {
                Language::Pt
            }
        }
        _ => Language::En,
    }
}

pub fn resolve(lang: Language) -> Language {
    if lang == Language::Auto {
        detect_windows_lang()
    } else {
        lang
    }
}

#[inline]
fn idx(lang: Language) -> usize {
    match resolve(lang) {
        Language::Fr => 1,
        Language::Es => 2,
        Language::De => 3,
        Language::Pl => 4,
        Language::Pt => 5,
        Language::PtBr => 6,
        _ => 0,
    }
}

pub fn page_title(lang: Language, page_id: i32) -> &'static str {
    let i = idx(lang);
    match page_id {
        1 => ["MAIN > FFB & STEERING", "PRINCIPAL > FFB & DIRECTION", "PRINCIPAL > FFB Y DIRECCIÓN", "HAUPT > FFB & LENKUNG", "GŁÓWNE > FFB I KIEROWNICA", "PRINCIPAL > FFB E DIREÇÃO", "PRINCIPAL > FFB E DIREÇÃO"][i],
        2 => ["MAIN > GEARBOX & CLUTCH", "PRINCIPAL > BOÎTE & EMBRAYAGE", "PRINCIPAL > CAJA Y EMBRAGUE", "HAUPT > GETRIEBE & KUPPLUNG", "GŁÓWNE > SKRZYNIA I SPRZĘGŁO", "PRINCIPAL > CAIXA E EMBRAIAGEM", "PRINCIPAL > CÂMBIO E EMBREAGEM"][i],
        3 => ["MAIN > CAMERA", "PRINCIPAL > CAMÉRA", "PRINCIPAL > CÁMARA", "HAUPT > KAMERA", "GŁÓWNE > KAMERA", "PRINCIPAL > CÂMARA", "PRINCIPAL > CÂMERA"][i],
        4 => ["MAIN > DEVICE BINDINGS", "PRINCIPAL > COMMANDES", "PRINCIPAL > CONTROLES", "HAUPT > STEUERUNG", "GŁÓWNE > PRZYPISANIA", "PRINCIPAL > CONTROLOS", "PRINCIPAL > CONTROLES"][i],
        5 => ["MAIN > FUN & ASSISTS", "PRINCIPAL > AIDES & FUN", "PRINCIPAL > ASISTENCIAS", "HAUPT > ASSISTENTEN", "GŁÓWNE > ASYSTY I ZABAWA", "PRINCIPAL > ASSISTÊNCIAS", "PRINCIPAL > ASSISTÊNCIAS"][i],
        6 => ["MAIN > HUD & SPEEDOMETER", "PRINCIPAL > HUD & COMPTEUR", "PRINCIPAL > HUD Y VELOCÍMETRO", "HAUPT > HUD & TACHO", "GŁÓWNE > HUD I LICZNIK", "PRINCIPAL > HUD E VELOCÍMETRO", "PRINCIPAL > HUD E VELOCÍMETRO"][i],
        _ => ["MAIN MENU", "MENU PRINCIPAL", "MENÚ PRINCIPAL", "HAUPTMENÜ", "MENU GŁÓWNE", "MENU PRINCIPAL", "MENU PRINCIPAL"][i],
    }
}

pub fn ui(lang: Language, key: &str) -> &'static str {
    let i = idx(lang);
    match key {
        "ACTIVE" => ["ACTIVE", "ACTIF", "ACTIVO", "AKTIV", "AKTYWNY", "ATIVO", "ATIVO"][i],
        "STANDBY" => ["STANDBY", "VEILLE", "ESPERA", "BEREIT", "GOTOWY", "ESPERA", "ESPERA"][i],
        "STALLED" => ["STALLED", "CALÉ", "CALADO", "ABGEWÜRGT", "ZGASŁ", "PARADO", "APAGOU"][i],
        "GRIND" => ["GRIND!", "CRAQUE!", "¡RASCA!", "KRACHT!", "ZGRZYT!", "ARRANHA!", "ARRANHA!"][i],
        "CRANKING" => ["CRANKING", "DÉMARRAGE", "ARRANCANDO", "STARTET", "ROZRUCH", "A LIGAR", "LIGANDO"][i],
        "CRUISE" => ["CRUISE", "RÉGULAT.", "CRUCERO", "TEMPOMAT", "TEMPOMAT", "CRUZEIRO", "PILOTO"][i],
        "SHIFT" => ["SHIFT", "PASSER", "CAMBIA", "SCHALTEN", "ZMIEŃ", "MUDAR", "TROCAR"][i],
        "SAVED" => ["SAVED", "ENREG.", "GUARDADO", "GESPEICH.", "ZAPISANO", "GUARDADO", "SALVO"][i],
        "RUN" => ["RUN", "OK", "EJEC.", "START", "URUCH.", "OK", "IR"][i],
        "PRESS_INPUT" => ["PRESS INPUT", "APPUYER", "PULSAR", "TASTE DR.", "NACIŚNIJ", "PREMIR", "APERTE"][i],
        "NO_WHEEL" => ["No Wheel Detected", "Aucun volant détecté", "Sin volante detectado", "Kein Lenkrad erkannt", "Nie wykryto kierownicy", "Volante não detetado", "Volante não detectado"][i],
        "FOOTER_HINT" => [
            "F8 Close  ↑↓ Nav  ←→ Adjust  Enter Select  Bksp Back",
            "F8 Fermer  ↑↓ Nav  ←→ Régler  Entrée OK  Ret. Retour",
            "F8 Cerrar  ↑↓ Nav  ←→ Ajustar  Enter OK  Retro Atrás",
            "F8 Zu  ↑↓ Nav  ←→ Ändern  Enter OK  Rück Zurück",
            "F8 Zamknij  ↑↓ Nav  ←→ Zmień  Enter OK  Bksp Wstecz",
            "F8 Fechar  ↑↓ Nav  ←→ Ajustar  Enter OK  Bksp Voltar",
            "F8 Fechar  ↑↓ Nav  ←→ Ajustar  Enter OK  Bksp Voltar",
        ][i],
        "SUBTITLE" => [
            "SIMULATION & DRIVETRAIN  v3.1",
            "SIMULATION & TRANSMISSION  v3.1",
            "SIMULACIÓN Y TRANSMISIÓN  v3.1",
            "SIMULATION & ANTRIEB  v3.1",
            "SYMULACJA I NAPĘD  v3.1",
            "SIMULAÇÃO E TRANSMISSÃO  v3.1",
            "SIMULAÇÃO E CÂMBIO  v3.1",
        ][i],
        "CLUTCH_CRANK" => ["CLUTCH / CRANK", "EMBRAY. / DÉM.", "EMBR. / ARRAN.", "KUPPL. / START", "SPRZĘG. / ROZR.", "EMB. / LIGAR", "EMBR. / LIGAR"][i],
        "PRESS_CLUTCH" => ["PRESS CLUTCH", "EMBRAYEZ", "PISA EMBRAGUE", "KUPPL. TRETEN", "WCIŚNIJ SPRZ.", "CARREGA EMB.", "PISE EMBR."][i],
        "GRIP" => ["GRIP", "ADHÉR.", "AGARRE", "GRIP", "PRZYCZ.", "ADER.", "ADER."][i],
        "GMAP" => ["G-MAP", "G-MAP", "G-MAP", "G-MAP", "G-MAP", "G-MAP", "G-MAP"][i],
        "FFB_TRACE" => ["FFB TRACE", "TRACE FFB", "GRÁF. FFB", "FFB KURVE", "WYKR. FFB", "GRÁF. FFB", "GRÁF. FFB"][i],
        "LIVE" => ["Live", "Actif", "En vivo", "Live", "Na żywo", "Ao vivo", "Ao vivo"][i],
        _ => "",
    }
}

pub fn item_label(lang: Language, id: i32, fallback: &'static str) -> &'static str {
    let i = idx(lang);
    if i == 0 {
        return fallback;
    }
    match id {
        // Main Menu
        1 => ["FFB & Steering", "FFB & Direction", "FFB y Dirección", "FFB & Lenkung", "FFB i Kierownica", "FFB e Direção", "FFB e Direção"][i],
        2 => ["Gearbox & Clutch", "Boîte & Embrayage", "Caja y Embrague", "Getriebe & Kupplung", "Skrzynia i Sprzęgło", "Caixa e Embraiagem", "Câmbio e Embreagem"][i],
        3 => ["Camera", "Caméra", "Cámara", "Kamera", "Kamera", "Câmara", "Câmera"][i],
        8 => ["HUD & Speedometer", "HUD & Compteur", "HUD y Velocímetro", "HUD & Tacho", "HUD i Licznik", "HUD e Velocímetro", "HUD e Velocímetro"][i],
        4 => ["Device Bindings", "Commandes", "Controles", "Steuerung", "Przypisania", "Controlos", "Controles"][i],
        7 => ["Fun & Assists", "Aides & Fun", "Asistencias", "Assistenten", "Asysty i Zabawa", "Assistências", "Assistências"][i],
        9 => ["Language", "Langue", "Idioma", "Sprache", "Język", "Idioma", "Idioma"][i],
        51 => ["Export Diagnostics Report", "Exporter diagnostic", "Exportar diagnóstico", "Diagnose exportieren", "Eksportuj diagnostykę", "Exportar diagnóstico", "Exportar diagnóstico"][i],
        52 => ["Calibrate Pedals (Wizard)", "Calibrer pédales (Assist.)", "Calibrar pedales (Asist.)", "Pedale kalibrieren", "Kalibracja pedałów", "Calibrar pedais", "Calibrar pedais"][i],
        53 => ["Export Setup Code", "Exporter code réglage", "Exportar código setup", "Setup-Code export.", "Eksportuj kod setupu", "Exportar código setup", "Exportar código setup"][i],
        54 => ["Import Setup Code", "Importer code réglage", "Importar código setup", "Setup-Code import.", "Importuj kod setupu", "Importar código setup", "Importar código setup"][i],
        55 => ["Check for Updates", "Vérifier mises à jour", "Buscar actualizaciones", "Nach Updates suchen", "Sprawdź aktualizacje", "Procurar atualizações", "Verificar atualizações"][i],
        5 => ["Save Config (WheelFFB.ini)", "Enregistrer (WheelFFB.ini)", "Guardar config (WheelFFB.ini)", "Speichern (WheelFFB.ini)", "Zapisz (WheelFFB.ini)", "Guardar config (WheelFFB.ini)", "Salvar config (WheelFFB.ini)"][i],
        6 => ["Reset to Defaults", "Réinitialiser", "Restablecer", "Standardwerte", "Przywróć domyślne", "Repor predefinições", "Restaurar padrões"][i],
        // FFB & Steering
        10 => ["Driving Preset", "Profil FFB", "Perfil FFB", "FFB-Profil", "Profil FFB", "Perfil FFB", "Perfil FFB"][i],
        11 => ["Master FFB Gain", "Force FFB globale", "Fuerza FFB global", "Gesamt-FFB-Stärke", "Siła ogólna FFB", "Força FFB geral", "Força FFB geral"][i],
        12 => ["Self-Align / Grip Torque", "Retour d'alignement", "Par de alineación", "Rückstellmoment", "Moment prostujący", "Torque de alinhamento", "Torque de alinhamento"][i],
        13 => ["Steering Damper", "Amortisseur direction", "Amortiguador", "Lenkdämpfer", "Tłumienie kierownicy", "Amortecedor direção", "Amortecedor direção"][i],
        14 => ["Min Force (Deadzone)", "Force minimale", "Fuerza mínima", "Minimalkraft", "Minimalna siła", "Força mínima", "Força mínima"][i],
        15 => ["Road / Offroad / Water", "Route / Terre / Eau", "Asfalto / Tierra / Agua", "Straße / Gelände / Wasser", "Droga / Szuter / Woda", "Estrada / Terra / Água", "Estrada / Terra / Água"][i],
        16 => ["Engine & ABS Rumble", "Vibrations moteur/ABS", "Vibración motor/ABS", "Motor- & ABS-Vib.", "Wibracje silnika/ABS", "Vibração motor/ABS", "Vibração motor/ABS"][i],
        17 => ["Wheel Range (HW)", "Angle volant (Mat.)", "Rango volante (HW)", "Lenkradwinkel (HW)", "Zakres kierownicy", "Ângulo volante (HW)", "Ângulo volante (HW)"][i],
        18 => ["Steer Lock (Game)", "Angle braquage (Jeu)", "Bloqueo (Juego)", "Lenkeinschlag (Spiel)", "Obrót w grze", "Ângulo viragem (Jogo)", "Ângulo esterço (Jogo)"][i],
        19 => ["Anti-Deadzone", "Anti-zone morte", "Anti-zona muerta", "Anti-Totzone", "Anty-martwa strefa", "Anti-zona morta", "Anti-zona morta"][i],
        20 => ["Wheel & FFB Active", "Volant & FFB actifs", "Volante y FFB activos", "Lenkrad & FFB aktiv", "Kierownica i FFB akt.", "Volante e FFB ativos", "Volante e FFB ativos"][i],
        21 => ["Invert FFB Polarity", "Inverser FFB", "Invertir FFB", "FFB invertieren", "Odwróć FFB", "Inverter FFB", "Inverter FFB"][i],
        22 => ["FFB Soft-Clip Guard", "Limiteur doux FFB", "Soft-Clip FFB", "FFB Soft-Clip", "Miękki limiter FFB", "Soft-Clip FFB", "Soft-Clip FFB"][i],
        23 => ["Auto-FFB Clipping Tuner", "Réglage auto FFB", "Auto-ajuste FFB", "Auto-FFB-Regelung", "Auto-kalibracja FFB", "Auto-ajuste FFB", "Auto-ajuste FFB"][i],
        24 => ["FFB Safety Guard & Fade", "Sécurité & fondu FFB", "Seguridad FFB", "FFB-Schutz & Einbl.", "Ochrona FFB i fade", "Segurança FFB", "Segurança FFB"][i],
        25 => ["Direct 1:1 Steering Hook", "Direction directe 1:1", "Dirección directa 1:1", "Direkte 1:1-Lenkung", "Bezpośrednie 1:1", "Direção direta 1:1", "Direção direta 1:1"][i],
        26 => ["Auto Per-Car Steer Lock", "Angle auto par auto", "Bloqueo auto/coche", "Auto-Einschlag/Auto", "Auto-obrót na auto", "Ângulo auto/carro", "Ângulo auto/carro"][i],
        27 => ["Vehicle Mass FFB Weight", "Poids FFB selon masse", "Peso FFB por masa", "FFB nach Fahrzeuggewicht", "Masa auta w FFB", "Peso FFB por massa", "Peso FFB por massa"][i],
        83 => ["Auto Vehicle Class FFB", "FFB auto par catégorie", "FFB auto por clase", "Auto-Fahrzeugklasse FFB", "Auto-profil klasy auta", "FFB auto por classe", "FFB auto por classe"][i],
        28 => ["FFB Gain (This Car)", "Gain FFB (ce véh.)", "FFB (este coche)", "FFB-Stärke (Auto)", "FFB (to auto)", "FFB (este carro)", "FFB (este carro)"][i],
        29 => ["Engine Braking", "Frein moteur", "Freno motor", "Motorbremse", "Hamowanie silnikiem", "Travão motor", "Freio motor"][i],
        // Gearbox & Clutch
        30 => ["Transmission Mode", "Transmission", "Transmisión", "Getriebeart", "Tryb skrzyni", "Transmissão", "Câmbio"][i],
        31 => ["Realistic Clutch & Stall", "Embrayage réaliste", "Embrague realista", "Realist. Kupplung", "Realistyczne sprzęgło", "Embraiagem realista", "Embreagem realista"][i],
        32 => ["Clutch Realism", "Réalisme embrayage", "Realismo embrague", "Kupplungs-Realismus", "Realizm sprzęgła", "Realismo embraiagem", "Realismo embreagem"][i],
        33 => ["Pedals as Keys (PWM)", "Pédales en touches (PWM)", "Pedales teclas (PWM)", "Pedale als Tasten", "Pedały jako klawisze", "Pedais teclas (PWM)", "Pedais teclas (PWM)"][i],
        34 => ["Pedal Deadzone", "Zone morte pédales", "Zona muerta pedales", "Pedal-Totzone", "Martwa strefa pedałów", "Zona morta pedais", "Zona morta pedais"][i],
        35 => ["Clutch Bite Point", "Point de patinage", "Punto de mordida", "Schleifpunkt", "Punkt łapania sprzęgła", "Ponto de embraiagem", "Ponto de embreagem"][i],
        36 => ["Shift-Point Wheel Pulse", "Impulsion passage", "Pulso de cambio", "Schalt-Impuls", "Impuls zmiany biegu", "Pulso de mudança", "Pulso de troca"][i],
        37 => ["Freewheel Coasting", "Roue libre (point mort)", "Rueda libre (neutro)", "Freilauf (Leerlauf)", "Wolne koło (luz)", "Roda livre (ponto morto)", "Roda livre (neutro)"][i],
        38 => ["Hill-Hold Assist", "Aide démarrage côte", "Asist. en pendiente", "Berganfahrhilfe", "Asystent podjazdu", "Auxílio em subida", "Assistente de rampa"][i],
        // Camera
        40 => ["Camera Follow Mode", "Mode caméra", "Modo cámara", "Kameramodus", "Tryb kamery", "Modo câmara", "Modo câmera"][i],
        41 => ["Camera Follow Speed", "Vitesse suivi caméra", "Velocidad cámara", "Kamerageschw.", "Szybkość kamery", "Velocidade câmara", "Velocidade câmera"][i],
        42 => ["Drift Apex Look", "Regard apex drift", "Mirada ápice drift", "Drift-Scheitelpunkt", "Patrzenie w szczyt", "Olhar ápice drift", "Olhar ápice drift"][i],
        46 => ["FP Seat Fore / Aft", "Siège avant / arrière", "Asiento adel./atrás", "Sitz vor / zurück", "Fotel przód / tył", "Banco frente / trás", "Banco frente / trás"][i],
        47 => ["FP Seat Height", "Hauteur siège", "Altura asiento", "Sitzhöhe", "Wysokość fotela", "Altura banco", "Altura banco"][i],
        48 => ["FP Dynamic Speed FOV", "FOV dynamique vitesse", "FOV dinámico veloc.", "Dynamisches FOV", "Dynamiczne FOV", "FOV dinâmico veloc.", "FOV dinâmico veloc."][i],
        49 => ["FP Base FOV (This Car)", "FOV base (ce véh.)", "FOV base (coche)", "Basis-FOV (Auto)", "Bazowe FOV (auto)", "FOV base (carro)", "FOV base (carro)"][i],
        79 => ["Cabin Wheel Sync", "Synchro volant cockpit", "Volante cabina 1:1", "Cockpit-Lenkrad 1:1", "Kierownica w kabinie", "Volante cockpit 1:1", "Volante cockpit 1:1"][i],
        // HUD
        43 => ["RPM & Speed HUD", "HUD vitesse & RPM", "HUD veloc. y RPM", "Drehzahl- & Tacho-HUD", "HUD prędkości i RPM", "HUD veloc. e RPM", "HUD veloc. e RPM"][i],
        44 => ["Speedometer Unit", "Unité de vitesse", "Unidad velocidad", "Einheit", "Jednostka prędkości", "Unidade velocidade", "Unidade velocidade"][i],
        71 => ["HUD Tachometer Ring", "Compte-tours radial", "Tacómetro radial", "Drehzahl-Ring", "Pierścień obrotów", "Taquímetro radial", "Conta-giros radial"][i],
        72 => ["HUD Steering Angle Bar", "Barre angle direction", "Barra de dirección", "Lenkwinkel-Balken", "Pasek skrętu", "Barra de direção", "Barra de direção"][i],
        73 => ["HUD RPM Shift Strip", "Bandeau LED RPM", "Tira LED de RPM", "LED-Schaltleiste", "Pasek LED zmiany", "Barra LED RPM", "Barra LED RPM"][i],
        45 => ["HUD Telemetry Panel", "Panneau télémétrie", "Panel telemetría", "Telemetrie-Panel", "Panel telemetrii", "Painel telemetria", "Painel telemetria"][i],
        74 => ["HUD Pedal & FFB Bars", "Barres pédales & FFB", "Barras pedales y FFB", "Pedal- & FFB-Balken", "Paski pedałów i FFB", "Barras pedais e FFB", "Barras pedais e FFB"][i],
        75 => ["HUD 4-Corner Tire Grip", "Adhérence 4 pneus", "Agarre 4 ruedas", "4-Reifen-Grip", "Przyczepność opon", "Aderência 4 pneus", "Aderência 4 pneus"][i],
        76 => ["HUD G-Force Meter", "G-mètre", "Medidor G", "G-Kraft-Messer", "Wskaźnik przeciążeń", "Medidor G", "Medidor G"][i],
        80 => ["HUD FFB Trace Graph", "Courbe FFB temps réel", "Gráfico FFB en vivo", "Live-FFB-Kurve", "Wykres FFB na żywo", "Gráfico FFB ao vivo", "Gráfico FFB ao vivo"][i],
        81 => ["HUD Theme", "Thème du HUD", "Tema del HUD", "HUD-Design", "Motyw HUD", "Tema do HUD", "Tema do HUD"][i],
        82 => ["HUD Drift & 0-100 Timer", "Angle drift & 0-100", "Ángulo drift y 0-100", "Drift & 0-100 Timer", "Drift i stoper 0-100", "Drift e timer 0-100", "Drift e timer 0-100"][i],
        84 => ["CSV Telemetry Logger", "Journal télémétrie CSV", "Registro telemetría CSV", "CSV-Telemetrie-Log", "Zapis telemetrii CSV", "Registo telemetria CSV", "Log telemetria CSV"][i],
        77 => ["HUD Position", "Position HUD", "Posición HUD", "HUD-Position", "Pozycja HUD", "Posição HUD", "Posição HUD"][i],
        78 => ["HUD Opacity", "Opacité HUD", "Opacidad HUD", "HUD-Deckkraft", "Przezroczystość HUD", "Opacidade HUD", "Opacidade HUD"][i],
        // Bindings extras
        120 => ["Left Turn Signal", "Clignotant gauche", "Intermitente izq.", "Blinker links", "Kierunkowskaz lewy", "Pisca esquerda", "Seta esquerda"][i],
        121 => ["Right Turn Signal", "Clignotant droit", "Intermitente der.", "Blinker rechts", "Kierunkowskaz prawy", "Pisca direita", "Seta direita"][i],
        122 => ["Hazard Lights", "Feux de détresse", "Luces emergencia", "Warnblinker", "Światła awaryjne", "Quatro piscas", "Pisca-alerta"][i],
        123 => ["Cruise Speed +5", "Régulateur +5", "Crucero +5", "Tempomat +5", "Tempomat +5", "Cruzeiro +5", "Piloto +5"][i],
        124 => ["Cruise Speed -5", "Régulateur -5", "Crucero -5", "Tempomat -5", "Tempomat -5", "Cruzeiro -5", "Piloto -5"][i],
        // Fun & Assists
        68 => ["Drift Mode", "Mode Drift", "Modo Drift", "Drift-Modus", "Tryb Driftu", "Modo Drift", "Modo Drift"][i],
        69 => ["Pop & Bang Wheel Kick", "Pops & Bangs volant", "Petardeo volante", "Fehlzündungs-Kick", "Strzały z wydechu", "Pop & Bang volante", "Pop & Bang volante"][i],
        39 => ["Redline Shift Beep", "Bip de changement", "Pitido de cambio", "Schalt-Piepton", "Sygnał zmiany biegu", "Bip de mudança", "Bipe de troca"][i],
        125 => ["Burnout / Line Lock", "Burnout / Line Lock", "Quemar rueda / Lock", "Burnout / Line Lock", "Palenie gumy / Lock", "Burnout / Line Lock", "Burnout / Line Lock"][i],
        126 => ["Flash High-Beams", "Appel de phares", "Ráfaga de luces", "Lichthupe", "Mrugnięcie długimi", "Sinal de luzes", "Piscar farol alto"][i],
        127 => ["Glance Left (FP)", "Regarder gauche", "Mirar izquierda", "Links schauen", "Spójrz w lewo", "Olhar esquerda", "Olhar esquerda"][i],
        128 => ["Glance Right (FP)", "Regarder droite", "Mirar derecha", "Rechts schauen", "Spójrz w prawo", "Olhar direita", "Olhar direita"][i],
        129 => ["Look Back / Rear", "Regarder arrière", "Mirar atrás", "Nach hinten", "Spójrz za siebie", "Olhar atrás", "Olhar atrás"][i],
        130 => ["Zone Gate A (Start)", "Zone Porte A (Départ)", "Puerta A (Inicio)", "Zone Tor A (Start)", "Bramka strefy A", "Porta A (Início)", "Portão A (Início)"][i],
        131 => ["Zone Gate B (Finish)", "Zone Porte B (Arrivée)", "Puerta B (Meta)", "Zone Tor B (Ziel)", "Bramka strefy B", "Porta B (Meta)", "Portão B (Chegada)"][i],
        132 => ["Auto Reverse Toggle", "Marche arrière auto", "Marcha atrás auto", "Auto-Rückwärtsgang", "Auto bieg wsteczny", "Marcha-atrás auto", "Ré automática"][i],
        56 => ["Clear All Bindings", "Effacer les touches", "Borrar controles", "Belegungen löschen", "Wyczyść przyciski", "Limpar controlos", "Limpar controles"][i],
        57 => ["FFB Smoothing", "Lissage FFB", "Suavizado FFB", "FFB-Glättung", "Wygładzanie FFB", "Suavização FFB", "Suavização FFB"][i],
        58 => ["Manual Ignition Only", "Contact manuel seul.", "Encendido manual", "Nur manuelle Zündung", "Tylko ręczny zapłon", "Ignição manual", "Ignição manual"][i],
        59 => ["Keep Engine On Exit", "Moteur actif en sortie", "Motor activo al salir", "Motor an beim Ausst.", "Silnik włączony", "Motor ligado ao sair", "Motor ligado ao sair"][i],
        142 => ["SimHub UDP Telemetry", "Télémétrie SimHub UDP", "Telemetría SimHub UDP", "SimHub UDP-Telemetrie", "Telemetria SimHub UDP", "Telemetria SimHub UDP", "Telemetria SimHub UDP"][i],
        143 => ["SimHub UDP Port", "Port UDP SimHub", "Puerto UDP SimHub", "SimHub UDP-Port", "Port UDP SimHub", "Porta UDP SimHub", "Porta UDP SimHub"][i],
        85 => ["HUD Scale", "Échelle HUD", "Escala HUD", "HUD-Skalierung", "Skala HUD", "Escala HUD", "Escala HUD"][i],
        86 => ["HUD Session Stats Card", "Carte stats session", "Tarjeta estadísticas", "Sitzungs-Statistiken", "Karta statystyk", "Cartão estatísticas", "Card estatísticas"][i],
        87 => ["Cabin Sound FX", "Effets sonores cabine", "Sonidos de cabina", "Cockpit-Sounds", "Dźwięki kabiny", "Sons de cabine", "Sons de cabine"][i],
        88 => ["Sound FX Volume", "Volume sons cabine", "Volumen sonidos", "Sound-Lautstärke", "Głośność dźwięków", "Volume sons", "Volume sons"][i],
        89 => ["Auto Reverse Camera", "Caméra recul auto", "Cámara marcha atrás", "Auto-Rückfahrkamera", "Auto kamera wsteczna", "Câmara marcha-atrás", "Câmera ré auto"][i],
        90 => ["Traction Control (TC)", "Contrôle traction (TC)", "Control tracción (TC)", "Traktionskontrolle", "Kontrola trakcji (TC)", "Controlo tração (TC)", "Controle tração (TC)"][i],
        91 => ["ABS Anti-Lock Brakes", "ABS antiblocage", "Frenos ABS", "ABS-Bremssystem", "System ABS", "Travões ABS", "Freios ABS"][i],
        92 => ["Handbrake Curve", "Courbe frein à main", "Curva freno mano", "Handbrems-Kurve", "Krzywa ręcznego", "Curva travão mão", "Curva freio de mão"][i],
        93 => ["Test FFB: Left Kick", "Test FFB : gauche", "Test FFB: izquierda", "FFB-Test: Links", "Test FFB: lewo", "Teste FFB: esquerda", "Teste FFB: esquerda"][i],
        94 => ["Test FFB: Right Kick", "Test FFB : droite", "Test FFB: derecha", "FFB-Test: Rechts", "Test FFB: prawo", "Teste FFB: direita", "Teste FFB: direita"][i],
        95 => ["Test FFB: Sine Sweep", "Test FFB : balayage", "Test FFB: barrido", "FFB-Test: Sinus", "Test FFB: sinus", "Teste FFB: varrimento", "Teste FFB: varredura"][i],
        96 => ["Rescan USB Devices", "Rescanner USB", "Reescanear USB", "USB neu scannen", "Odśwież USB", "Procurar USB", "Buscar USB"][i],
        97 => ["Save Preset (This Car)", "Sauver profil (auto)", "Guardar preset (coche)", "Profil speichern", "Zapisz preset (auto)", "Guardar preset", "Salvar preset (carro)"][i],
        98 => ["Clear Preset (This Car)", "Effacer profil (auto)", "Borrar preset (coche)", "Profil löschen", "Usuń preset (auto)", "Limpar preset", "Limpar preset (carro)"][i],
        60 => ["Drift Counter-Steer Boost", "Aide contre-braquage", "Ayuda contravolante", "Drift-Gegenlenkhilfe", "Wsparcie kontry driftu", "Ajuda contravolante", "Ajuda contraesterço"][i],
        61 => ["2-Step Launch Control", "Launch Control 2-Step", "Launch Control", "Launch Control", "Launch Control", "Launch Control", "Launch Control"][i],
        62 => ["Auto-Blip Downshift", "Coup de gaz rétro.", "Auto-blip bajar", "Auto-Zwischengas", "Auto-przegazówka", "Auto-blip reduzir", "Auto-blip reduzir"][i],
        67 => ["Ignition-Cut Upshift", "Coupure allumage", "Corte encendido", "Zündunterbrechung", "Odcięcie zapłonu", "Corte ignição", "Corte ignição"][i],
        63 => ["Rack Weight (Power Steer)", "Poids crémaillère", "Peso dirección", "Lenkkraft", "Opór przekładni", "Peso direção", "Peso direção"][i],
        64 => ["Dry-Steer Tire Scrub", "Frottement pneus arrêt", "Rozamiento en parado", "Stand-Lenkwiderstand", "Opór opon na postoju", "Atrito parado", "Atrito parado"][i],
        65 => ["Cruise Control", "Régulateur vitesse", "Control de crucero", "Tempomat", "Tempomat", "Cruise Control", "Piloto automático"][i],
        66 => ["City Speed Limiter", "Limiteur de vitesse", "Limitador velocidad", "Geschw.-Begrenzer", "Ogranicznik prędkości", "Limitador velocidade", "Limitador velocidade"][i],
        _ => fallback,
    }
}

pub fn item_desc(lang: Language, id: i32, fallback: &'static str) -> &'static str {
    let i = idx(lang);
    if i == 0 {
        return fallback;
    }
    match id {
        1 => ["", "Profils FFB, force, retour, amortisseur et angle de braquage.", "Perfiles FFB, fuerza, alineación, amortiguador y giro.", "FFB-Profile, Stärke, Rückstellung, Dämpfer und Lenkwinkel.", "Profile FFB, siła, prostowanie, tłumienie i kąt obrotu.", "Perfis FFB, força, alinhamento, amortecedor e ângulo.", "Perfis FFB, força, alinhamento, amortecedor e ângulo."][i],
        2 => ["", "Boîte auto / séquentielle / en H, embrayage réaliste et calage.", "Caja auto / secuencial / en H, embrague realista y calado.", "Automatik / Sequenziell / H-Schaltung, Kupplung & Abwürgen.", "Automat / sekwencja / H-shifter, sprzęgło i gaśnięcie.", "Auto / sequencial / em H, embraiagem realista.", "Auto / sequencial / em H, embreagem realista."][i],
        3 => ["", "Caméra suivi / apex drift, siège vue cockpit et FOV par voiture.", "Cámara de seguimiento / drift, asiento y FOV por coche.", "Verfolgung / Drift-Kamera, Cockpit-Sitz & Auto-FOV.", "Kamera pościgu / drift, pozycja fotela i FOV na auto.", "Câmara seguimento / drift, banco e FOV por carro.", "Câmera perseguição / drift, banco e FOV por carro."][i],
        8 => ["", "Personnaliser compteur, compte-tours, thèmes, pédales, pneus et G.", "Personalizar velocímetro, temas, pedales, neumáticos y G.", "Tacho, Themen, Drehzahlband, Pedale, Reifen & G anpassen.", "Dostosuj licznik, motywy, pedały, opony i wskaźnik G.", "Personalizar velocímetro, temas, pedais, pneus e G.", "Personalizar velocímetro, temas, pedais, pneus e G."][i],
        4 => ["", "Assigner volant, pédales, palettes, clignotants et assistant boîte.", "Asignar volante, pedales, levas, intermitentes y asistente.", "Lenkrad, Pedale, Schaltwippen, Blinker & Assistent belegen.", "Przypisz kierownicę, pedały, łopatki, kierunkowskazy.", "Atribuir volante, pedais, patilhas, piscas e assistente.", "Atribuir volante, pedais, borboletas, setas e assistente."][i],
        7 => ["", "Mode Drift, Launch Control, Auto-Blip, régulateur et limiteur.", "Modo Drift, Launch Control, Auto-Blip, crucero y limitador.", "Drift-Modus, Launch Control, Zwischengas & Tempomat.", "Tryb Driftu, Launch Control, przegazówka i tempomat.", "Modo Drift, Launch Control, Auto-Blip e cruzeiro.", "Modo Drift, Launch Control, Auto-Blip e piloto."][i],
        9 => ["", "Langue du menu et du HUD (changement instantané).", "Idioma del menú y del HUD (cambio inmediato).", "Menü- und HUD-Sprache (sofortige Umschaltung).", "Język menu i HUD (zmiana na żywo).", "Idioma do menu e HUD (alteração imediata).", "Idioma do menu e HUD (troca imediata)."][i],
        5 => ["", "Enregistrer tous les réglages et touches dans WheelFFB.ini.", "Guardar todos los ajustes y controles en WheelFFB.ini.", "Alle Einstellungen und Belegungen in WheelFFB.ini speichern.", "Zapisz wszystkie ustawienia i przyciski do WheelFFB.ini.", "Guardar definições e controlos em WheelFFB.ini.", "Salvar configurações e controles em WheelFFB.ini."][i],
        6 => ["", "Réinitialiser les réglages (conserve vos touches assignées).", "Restablecer valores (conserva tus controles asignados).", "Standardwerte laden (Tastenbelegungen bleiben erhalten).", "Przywróć domyślne (zachowuje przypisania urządzeń).", "Repor valores (mantém os controlos atribuídos).", "Restaurar padrões (mantém seus controles atribuídos)."][i],
        51 => ["", "Crée WheelFFB_diag.txt avec appareils, hooks et journal.", "Crea WheelFFB_diag.txt con dispositivos, hooks y registro.", "Erstellt WheelFFB_diag.txt mit Geräten, Hooks & Log.", "Tworzy WheelFFB_diag.txt ze sprzętem, hookami i logiem.", "Cria WheelFFB_diag.txt com dispositivos, hooks e log.", "Cria WheelFFB_diag.txt com dispositivos, hooks e log."][i],
        53 => ["", "Enregistre un code WFFB1 partageable dans WheelFFB_setup.txt.", "Guarda un código WFFB1 compartible en WheelFFB_setup.txt.", "Speichert teilbaren WFFB1-Code in WheelFFB_setup.txt.", "Zapisuje kod WFFB1 do udostępnienia w WheelFFB_setup.txt.", "Guarda código WFFB1 partilhável em WheelFFB_setup.txt.", "Salva código WFFB1 compartilhável em WheelFFB_setup.txt."][i],
        54 => ["", "Charge un code WFFB1 depuis WheelFFB_setup.txt.", "Carga un código WFFB1 desde WheelFFB_setup.txt.", "Lädt einen WFFB1-Code aus WheelFFB_setup.txt.", "Wczytuje kod WFFB1 z pliku WheelFFB_setup.txt.", "Carrega código WFFB1 de WheelFFB_setup.txt.", "Carrega código WFFB1 de WheelFFB_setup.txt."][i],
        55 => ["", "Vérifie GitHub uniquement quand vous appuyez sur Entrée.", "Comprueba GitHub solo cuando pulsas Enter.", "Prüft GitHub nur beim Drücken von Enter.", "Sprawdza GitHub dopiero po naciśnięciu Enter.", "Verifica o GitHub apenas ao premir Enter.", "Verifica o GitHub apenas ao apertar Enter."][i],
        68 => ["", "Contre-braquage Assetto, ratio rapide et coup d'embrayage auto.", "Contravolante Assetto, giro rápido y embrague auto.", "Assetto-Gegenlenken, direkte Übersetzung & Kupplung.", "Kontra Assetto, szybki skręt i auto-kopnięcie sprzęgła.", "Contravolante Assetto, rácio rápido e embraiagem.", "Contraesterço Assetto, relação rápida e embreagem."][i],
        84 => ["", "Enregistre la télémétrie à 25 Hz dans WheelFFB_telemetry.csv.", "Guarda telemetría a 25 Hz en WheelFFB_telemetry.csv.", "Speichert 25 Hz Telemetrie in WheelFFB_telemetry.csv.", "Zapisuje telemetrię 25 Hz do WheelFFB_telemetry.csv.", "Grava telemetria a 25 Hz em WheelFFB_telemetry.csv.", "Grava telemetria a 25 Hz em WheelFFB_telemetry.csv."][i],
        _ => fallback,
    }
}
