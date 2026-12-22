// ConquerorsAtlasRecruits row order. Variants share one switch per troop.
// Keep switch indices stable across updates. The flag is the Vampiric property.
#[rustfmt::skip]
pub const TROOPS: &[(&str, &str, bool)] = &[
    ("Азакский копьеметатель", "Azak Spearfighter", false),
    ("Азакский горлорез", "Azak Throatcutter", false),
    ("Азакский костолом", "Azak Mauler", false),
    ("Азакская шаманка", "Azak Shaman", false),
    ("Слоновая черепаха", "Elephant Tortoise", false),
    ("Квадрилла", "Quadrilla", false),
    ("Громила заблудших", "Lost Men Brute", false),
    ("Поборник заблудших", "Lost Men Zealot", false),
    ("Тягловой остеодонт", "Drudge Osseodon", false),
    ("Родич-барабанщик", "Wardrum Kin", false),
    ("Родич-шаман", "Shaman Kin", false),
    ("Дикий родич", "Feral Kin", false),
    ("Укрощённый исполин", "Subdued Behemoth", false),
    ("Демон-гаргулья", "Gargoyle Demon", false),
    ("Хребетный некромант", "Spined Necromancer", false),
    ("Таящийся упырь", "Skulking Ghoul", true),
    ("Эзомитский солдат", "Ezomyte Soldier", false),
    ("Эзомитский стрелок", "Ezomyte Sharpshooter", false),
    ("Эзомитский рыцарь", "Hedge Knight", false),
    ("Культистка-лучница", "Cultist Archer", false),
    ("Рубайла эзомитов", "Ezomyte Cleaver", false),
    ("Железная колдунья", "Iron Thaumaturgist", false),
    ("Серафим слепой веры", "Seraph of Blind Devotion", false),
    ("Спригган-скелет", "Skeleton Spriggan", false),
    ("Культистка-ведьма", "Cultist Witch", false),
    ("Фаридунская копейщица", "Faridun Spearwoman", false),
    ("Фаридунская метательница дротиков", "Faridun Javelineer", false),
    ("Фаридунский мечник", "Faridun Swordsman", false),
    ("Фаридунский носитель чумы", "Faridun Tormentor", false),
    ("Змеиная соплеменница", "Serpent Clan", false),
    ("Химера на цепи", "Chained Chimera", false),
    ("Тральщик Тасалио", "Tasalio Trawler", false),
    ("Рыбак с острогой", "Spearfisher", false),
    ("Воин каруи", "Karui Warrior", false),
    ("Рог войны предков", "Ancestral Hornbearer", false),
    ("Воин предков", "Ancestral Warrior", false),
    ("Шаман предков", "Ancestral Channeler", false),
    ("Первобытный дух", "Primal Spirit", false),
    ("Крылатый ужас", "Winged Horror", true),
    ("Кровавая орда", "Blood Horde", true),
    ("Кровавая армия", "Blood Army", true),
    ("Сангуарская химера", "Sanguar Chimera", true),
    ("Верующая лучница", "Bloodbound Archer", true),
    ("Верующий воин", "Execratus Poleaxe", true),
    ("Праведник с топором", "Bloodbound Axewielder", true),
    ("Офицер Сумеречного Ордена", "Bloodbound Officer", true),
    ("Рыцарь крови", "Bloodbound Retinue", true),
    ("Виверновая летучая мышь", "Wyvern Bat", true),
    ("Каменит-снайпер", "Gemling Sniper", false),
    ("Каменит-щитоносец", "Gemling Shieldbearer", false),
    ("Жрец Сумеречного Ордена", "Bloodbound Priest", true),
    ("Солдат Сумеречного Ордена", "Bloodbound Soldier", true),
];

const ROWS: [usize; 112] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14,
    14, 48, 48, 49, 49, 19, 19, 22, 22, 30, 30, 34, 34, 15, 15, 38, 38, 41, 41, 42, 42, 43, 43, 44,
    44, 50, 50, 50, 51, 51, 51, 47, 47,
];

pub const OUTPOST: &str = "Conquerors_Endgame_Recruit";

pub fn troop(row: u8) -> Option<usize> {
    ROWS.get(row as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variants_share_filters_and_unknown_rows_are_ignored() {
        for i in 0..TROOPS.len() {
            assert!(ROWS.contains(&i));
        }
        assert!(ROWS.iter().all(|&i| i < TROOPS.len()));
        assert_eq!(troop(49), troop(83));
        assert_eq!(TROOPS[troop(49).unwrap()].1, "Gemling Shieldbearer");
        assert!(TROOPS[troop(109).unwrap()].2);
        assert_eq!(troop(255), None);
    }
}
