# Сцены Ponder для проводов и плиток

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** у красного сплава, 16 изолированных проводов и 11 плиток открываются сцены Ponder, где сигнал считает то же ядро, что в игре.

**Architecture:** Create получает открытую функцию `add_scenes` и «живую часть» сцены: она каждый тик меняет блоки мира сцены и отдаёт прямоугольники для рисования. Мод `circuits` открывает стенд `bench`: те же `world::tick`, `agree` и `join` над собственным состоянием, без игры. Новый крейт `circuits/scenes` соединяет одно с другим и содержит десять раскадровок.

**Tech Stack:** Rust 2024, `create-engine` (правила Ponder), mod API из `core/`.

**Spec:** [2027-01-01-circuits-ponder-design.md](../specs/2027-01-01-circuits-ponder-design.md). Ссылки вида «§4.1» ведут туда.

## Отступления от дизайна

| В дизайне | В плане | Почему |
| --- | --- | --- |
| §4.3: тип блочной сущности `scene_wiring` со своей отрисовкой | Живая часть отдаёт прямоугольники, Create рисует их через `SceneFace`, как воду | Путь уже работает для воды, блоков и регистрации не нужно. Если снимок из задачи 2 плохой, возвращаемся к §4.3 |
| §6, `gate_create`: механизм трогается | Включены оба рычага: механизм встаёт. Один снят: трогается | Сцепление Create под сигналом разъединяет вал, иначе сцена показала бы то, чего в игре нет |
| §6: сцены плиток в плане плиток | Здесь, задача 5 | Плитки уже слиты без сцен |

## Global Constraints

- Мод: ветка `feature/circuits-ponder-scenes`, папка `D:/Projects/kubache-platform/kubache-mods-circuits`. Движок: ветка `feature/ponder-scenes` от `main`, новая папка `D:/Projects/kubache-platform/kubache-ponder`. Не пушить и не сливать без просьбы владельца.
- Оба репозитория публичные: без адресов, настроек и миров закрытого сервера, без ванильных текстур.
- `core/` не меняется. Мод `circuits` не знает о Create, Create не знает о проводах.
- Сцены и внешний вид самого Create остаются прежними.
- Раскадровка только строит, щёлкает рычаги и показывает текст. Лампы, индикаторы, пыль и сцепление меняет живая часть.
- Пока Ponder закрыт, цена нулевая: ни тика, ни графа.
- Сборки только `--profile fast`; сборка и игра через `tools/benchlock.py`. Форматировать только свои файлы: `rustfmt --edition 2024 <файл>`.
- Не читать код Project: Red 1.7.10 (`7616a95`).
- Сообщение коммита заканчивается строкой `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. Перемотка назад в середину задержки повторителя: картина та же, что при обычном показе (задача 3).
2. Сцена открыта в одиночной игре: схемы мира не меняются, даже если сцена упала с ошибкой (задача 2).
3. У предмета несколько сцен, и соседняя тикает рядом: у каждой свой граф (задача 3).
4. Раскадровка убрала опору: провод снят, старый сигнал за ним гаснет (задача 3).
5. Язык без перевода: показан английский текст, а не ключ (задача 1).

## Файлы

| Файл | За что отвечает |
| --- | --- |
| движок: `…/engine/src/ponder/live.rs` (новый) | `Live`, `LiveFace`, `Foreign` |
| движок: `…/engine/src/ponder/{scene,world}.rs` | вызовы живой части, `World::built` |
| движок: `…/glue/ponder/{load,tooltip,ui,screen,scene_draw}.rs`, `glue/foreign.rs`, `lib.rs` | чужие сцены в поиске, подсказке, текстах, опознании и рисовании; `add_scenes` |
| `circuits/src/bench.rs` (новый) | схема без игры: положить детали, тик, ответ, прямоугольники |
| `circuits/scenes/lib.rs` (новый) | список сцен и их предметы |
| `circuits/scenes/wiring.rs` (новый) | детали проводки в свойствах блока сцены |
| `circuits/scenes/live.rs` (новый) | живая часть: источники, приёмники, опора |
| `circuits/scenes/{wires,gates}.rs` (новые) | постройки и раскадровки |
| `overlay/crates/circuit-scenes-builtin/Cargo.toml` (новый), `overlay/{Cargo.toml,Cargo.lock,game/Cargo.toml}` | крейт `circuit-scenes` |
| `overlay/game/src/{links,main}.rs` | `create::add_scenes(links::circuit_scenes())` |
| `circuits/assets/kubache_circuits/lang/{en_us,ru_ru}.json` | тексты |

`…` это `mods/create-sunrise/create/src`. `<дерево>` это `D:/Projects/kubache-platform/circuits-tree`: его `mods/circuits` уже связан с рабочей папкой, `mods/create-sunrise` связывается с `kubache-ponder` в задаче 1. Файлы `overlay/` копируются в `<дерево>` после правки.

| Имя | Команда |
| --- | --- |
| тесты Ponder | `cargo test -q --offline --manifest-path D:/Projects/kubache-platform/kubache-ponder/mods/create-sunrise/create/src/engine/Cargo.toml ponder` |
| тесты Create | в `<дерево>`: `python tools/benchlock.py run --mode shared --label ponder-test -- cargo test --profile fast --offline -p create --lib ponder` |
| тесты мода | в `<дерево>`: `python tools/benchlock.py run --mode shared --label circuits-test -- cargo test --profile fast --offline -p circuits -p circuit-scenes --lib` |
| сборка | в `<дерево>`: `python tools/benchlock.py run --mode shared --label circuits-build -- cargo build --profile fast --offline -p kubache --features slim-title`, затем `python tools/stage_create.py --exe-dir core/target/fast` |

Тесты Ponder и сборки в `<дерево>` не зависят друг от друга, их запускают одновременно. После тестов игру собирают заново: они перезаписывают exe.

---

### Task 1: Чужие сцены в Create

**Files:**
- Create: `…/engine/src/ponder/live.rs`
- Modify: `…/engine/src/ponder/{mod,scene,world}.rs`, `…/glue/foreign.rs`, `…/glue/ponder/{load,tooltip,ui,screen,scene_draw}.rs`, `…/lib.rs`

**Interfaces:**
- Consumes: `Storyboard`, `World`, `State`, `Pos`, `Aabb`, `V3` из `create_engine::ponder`.
- Produces:

```rust
// create_engine::ponder::live
/// Прямоугольник в координатах сцены, до сдвига её части. `rgb` уже с тенью, без затухания части.
pub struct LiveFace { pub corners: [V3; 4], pub rgb: u32, pub sprite: Option<String>, pub uv: [[f32; 2]; 4] }
pub trait Live {
    /// Сцена началась заново, её мир восстановлен.
    fn begin(&mut self, world: &mut World);
    /// Один тик после инструкций раскадровки.
    fn tick(&mut self, world: &mut World);
    /// Блок рисует живая часть, игре его не отдают.
    fn draws(&self, state: &State) -> bool;
    fn faces(&self, world: &World, at: Pos) -> Vec<LiveFace>;
    /// В долях блока; для опознания.
    fn boxes(&self, world: &World, at: Pos) -> Vec<Aabb>;
    fn item(&self, world: &World, at: Pos) -> Option<String>;
}
#[derive(Clone, Copy)]
pub struct Foreign {
    pub items: &'static [&'static str],        // полные имена
    pub namespace: &'static str,               // `<namespace>.ponder.<сцена>.text_<n>` и `.header`
    pub build: fn(&mut World),
    pub board: Storyboard,
    pub live: fn() -> Box<dyn Live>,
}
impl Foreign { pub fn scene(&self) -> Scene; } // построить, скомпилировать, begin
// World
pub fn built(build: impl FnOnce(&mut World)) -> World; // запоминает построенное, как World::new
// Scene: новые поля `pub namespace: &'static str` ("create" по умолчанию) и `pub live: Option<Box<dyn Live>>`
// крейт create
pub use create_engine::ponder;
pub fn add_scenes(new: impl IntoIterator<Item = ponder::live::Foreign>);
```

Порядок у предмета: сначала сцены Create, потом добавленные. `Scene` перестаёт быть `Clone`: его никто не копирует.

- [ ] **Step 1: Завести папку и связать дерево.** `git -C D:/Projects/kubache-platform/kubache worktree add -b feature/ponder-scenes ../kubache-ponder main`. Папку `<дерево>/mods/create-sunrise` переименовать в `create-sunrise.old` и поставить на её место junction в `kubache-ponder/mods/create-sunrise`. Проверка: тесты Ponder и тесты Create проходят до правок.
- [ ] **Step 2: Написать тесты** в `live.rs`. `Counter`: живая часть, которая в `begin` обнуляет счёт, а в `tick` пишет его в свойство `n` блока `[0,1,0]`; `draws` верна только для этого блока.

```rust
#[test]
fn a_rewound_scene_is_as_it_was() {
    let mut s = FOREIGN.scene();
    (0..30).for_each(|_| s.tick());
    let at_30 = s.world.state(at(0, 1, 0)).cloned();
    (0..20).for_each(|_| s.tick());
    s.seek_to(30);
    assert_eq!(s.world.state(at(0, 1, 0)).cloned(), at_30);
    assert_eq!(at_30.unwrap().get("n"), Some("30"));
}
#[test]
fn the_living_part_sees_what_the_storyboard_did_in_the_same_tick() // раскадровка ставит камень в [1,1,0] на тике 5; `tick` запоминает тик, когда его увидел: 5
#[test]
fn what_was_built_comes_back() // World::built с камнем, put(air), restore(): камень на месте, size() прежний
#[test]
fn a_ray_finds_a_living_block_by_its_own_boxes() // block_at с `shape`, которая всегда пуста, попадает в [0,1,0]
```

В `glue/ponder/load.rs` и `ui.rs`:

```rust
#[test]
fn added_scenes_follow_create_s_own() // add_scenes для "create:shaft" и "test:thing": у shaft сначала две сцены Create, затем своя; у thing одна; у "test:other" ни одной
#[test]
fn a_foreign_text_has_its_own_key_and_falls_back_to_english() // words("test", "one", Scene(1, "Hi")): ключ "test.ponder.one.text_1", запасной текст "Hi"; у Create ключ прежний "create.ponder.<id>.text_1"
```

- [ ] **Step 3: Запустить, увидеть падение.** Тесты Ponder. Expected: FAIL, нет модуля `live`.
- [ ] **Step 4: Реализовать.** `Scene::begin` зовёт `live.begin` после `world.restore()`, `Scene::tick` зовёт `live.tick` после цикла инструкций. `block_at` для блока, который рисует живая часть, берёт `live.boxes`. `tooltip::item_tooltip` спрашивает общий поиск из `load`, а не `registry`. В `scene_draw::draw` у каждой показанной части: блоки с `draws` пропускаются, их `faces` проходят через `transform.point` и `dimmed(rgb, brightness)`, как вода. `screen::identify` сначала спрашивает `live.item`. Список чужих сцен хранится как `DIALS`: `RwLock<Vec<Foreign>>`.
- [ ] **Step 5: Запустить.** Тесты Ponder и тесты Create одновременно. Expected: PASS, прежние тесты без изменений.
- [ ] **Step 6: Commit** в `kubache-ponder`: `Let other mods add Ponder scenes with a living part`.

### Task 2: Стенд схемы и одна линия в игре

**Files:**
- Create: `circuits/src/bench.rs`, `circuits/scenes/{lib,wiring,live,wires}.rs`, `overlay/crates/circuit-scenes-builtin/Cargo.toml`
- Modify: `circuits/src/{lib,state,place,world,look,glow}.rs`, `overlay/Cargo.toml`, `overlay/Cargo.lock`, `overlay/game/Cargo.toml`, `overlay/game/src/{links,main}.rs`, `check.py`

**Interfaces:**
- Consumes: `Live`, `LiveFace`, `Foreign`, `World::built` (задача 1).
- Produces:

```rust
// circuits::bench; наружу также world::{Around, Beside}
pub struct Bench;
/// Прямоугольник детали: углы в долях блока, цвет с тенью.
pub struct Facet { pub corners: [[f32; 3]; 4], pub rgb: u32, pub sprite: Option<String>, pub uv: [[f32; 2]; 4] }
impl Bench {
    pub fn new() -> Bench;
    /// Детали блока теперь такие; пусто: их нет.
    pub fn lay(&mut self, pos: Pos, parts: &BTreeMap<Side, Part>, around: &dyn Around);
    pub fn tick(&mut self, around: &dyn Around);
    /// Как `world::answer` в игре.
    pub fn answer(&mut self, pos: Pos, side: Side, direct: bool) -> u8;
    pub fn signal(&mut self, pos: Pos, face: Side) -> u8;
    pub fn is_lit(&mut self, pos: Pos, face: Side) -> bool;
    pub fn facets(&mut self, pos: Pos) -> Vec<Facet>;
}
// circuits::state
/// Меняет состояние потока на `mine` на время `f` и возвращает прежнее даже при панике.
pub fn lend<R>(mine: &mut State, f: impl FnOnce() -> R) -> R;
// circuits::glow: то же, что glow.fsh без зерна и тумана
pub fn colour(signal: u8, shade: f32) -> u32;
// circuit_scenes::wiring: блок `kubache_circuits:wiring`, свойство на грань: `down=red_alloy_wire`, `east=or_gate.3.0` (имя.поворот.режим)
pub fn block(parts: &[(Side, Part)]) -> State;
pub fn parts(state: &State) -> BTreeMap<Side, Part>;
// circuit_scenes
pub fn all() -> Vec<create_engine::ponder::live::Foreign>;
```

`Bench` зовёт `place::agree`, `world::join`, `place::reach` и `world::tick` над своим `State`; правил сигнала в нём нет. Каждый тик он слушает все свои детали: их десятки. Крейт `circuit-scenes` зависит от `circuits`, `circuit-rules` и `create-engine`, не от `create`.

- [ ] **Step 1: Написать тесты** в `bench.rs`. `Yard(BTreeMap<Pos, Beside>, BTreeMap<Pos, u8>)`: блоки и сигналы источников.

```rust
#[test]
fn a_bench_gives_what_the_game_gives() {
    // источник 15 в [0,0,0], красный сплав на полу x = 1..=17
    assert_eq!(bench.signal([1, 0, 0], Side::Down), 255);
    assert_eq!(bench.signal([17, 0, 0], Side::Down), 239);
    assert_eq!(bench.answer([17, 0, 0], Side::East, false), 15);
}
#[test]
fn a_bench_leaves_the_circuits_of_the_world_alone() // state::open(), провод в мире; тик стенда; потом паника внутри lend через catch_unwind: в обоих случаях провод мира на месте
#[test]
fn the_glow_has_the_colours_of_the_shader() // colour(0, 1.0) == 0x6B0F08, colour(255, 1.0) == 0xFF381A, допуск 1 на канал
#[test]
fn a_dark_part_has_no_glow_and_a_lit_one_has() // без сигнала у всех Facet есть sprite; с сигналом есть Facet без sprite
```

и в `wiring.rs`: `every_part_is_read_back` (все 17 проводов и 11 плиток, 4 поворота, каждый режим).

- [ ] **Step 2: Запустить, увидеть падение.** Тесты мода. Expected: FAIL, нет модуля `bench`.
- [ ] **Step 3: Реализовать** стенд, `wiring.rs`, живую часть только с рычагом и опорой, и черновик сцены `red_alloy`: площадка 5×5, рычаг, три провода. Лицевые прямоугольники свечения поднять над тёмными на 1/4 пикселя: в экране глубина грубее, чем в мире.
- [ ] **Step 4: Запустить** тесты мода и `python check.py`. Expected: PASS. Собрать игру.
- [ ] **Step 5: Проверка риска в игре.** Навести курсор на красный сплав, удержать W, снять кадр при выключенном и включённом рычаге, с поворотом камеры. Должно быть: провод лежит на плите, текстура своя, горящий отличается от погашенного, щелей и мерцания нет, в логе нет `was not drawn`. Если плохо из-за `SceneFace`: остановиться, показать снимок владельцу и вернуться к §4.3.
- [ ] **Step 6: Commit** `Run a circuit without a world and show one wire in Ponder`.

### Task 3: Живая часть целиком

**Files:**
- Modify: `circuits/scenes/live.rs`

**Interfaces:**
- Consumes: `Bench`, `wiring::{block, parts}`, `World::{state, put, entity_mut}`.
- Produces:

```rust
pub struct Wired;                   // impl Live
impl Wired { pub fn new() -> Wired; }
/// Блок, который живая часть понимает. `None`: сцена с ним роняет тест.
pub fn known(state: &State) -> Option<Role>;
pub enum Role { Air, Plain, Source, Dust, Lamp, Nixie, Clutch, Wiring, Turning }
```

| Блок | Правило |
| --- | --- |
| `minecraft:lever`, `*_button` | `powered=true`: 15 вокруг, сильный сигнал в опору по `face` и `facing` |
| `minecraft:redstone_block` | 15 вокруг |
| `minecraft:redstone_wire` | `power` = наибольшее из источника рядом и соседней пыли минус 1 |
| `minecraft:redstone_lamp` | `lit`: зажигается сразу, гаснет через 4 тика без сигнала, как в игре |
| `create:nixie_tube` | `RedstoneStrength` в данных блока |
| `create:clutch` | `powered`; под сигналом скорость валов за ним 0, иначе скорость входа |
| `create:{shaft,cogwheel,creative_motor}` | `Turning`: вращается |
| камень, белый бетон, снежный блок, доски | `Plain`: опора, проводит сильный сигнал |

Провод, у которого опора не `Plain` и не лампа, снимается; пустой блок проводки становится воздухом. Выпавший предмет показывает раскадровка: `create_item_entity`.

- [ ] **Step 1: Написать тесты**: `a_lamp_goes_out_four_ticks_later`, `a_signal_goes_through_stone_to_a_lamp`, `dust_loses_one_a_block` (17 клеток: 15…1, 0, 0), `a_tube_shows_the_level`, `a_powered_clutch_stops_what_is_behind_it`, `a_wire_falls_with_its_support_and_its_lamp_goes_dark`, `two_scenes_do_not_hear_each_other`, `a_rewind_into_a_delay_is_exact` (повторитель с режимом 4, задержка 16: для каждого t от 0 до 60 `seek_to(t)` из конца даёт те же состояния ламп и `is_lit`, что обычный показ).
- [ ] **Step 2: Запустить, увидеть падение.** Тесты мода. Expected: FAIL на каждом.
- [ ] **Step 3: Реализовать** по таблице.
- [ ] **Step 4: Запустить.** Expected: PASS.
- [ ] **Step 5: Commit** `Let levers, dust, lamps, tubes and clutches live in a scene`.

### Task 4: Сцены проводов

**Files:**
- Modify: `circuits/scenes/{lib,wires}.rs`, `circuits/assets/kubache_circuits/lang/{en_us,ru_ru}.json`

**Interfaces:**
- Consumes: `Wired` (задача 3), `SceneBuilder`.
- Produces: `wires::{red_alloy, range, insulated, faces}: Foreign`; в тестах `circuit_scenes::tests::{every_scene(), at_key(scene, n)}`: `at_key` перематывает на конец ключевого кадра `n`.

Раскладка, `x` на восток, пол на `y` = 0, детали на `y` ≥ 1:

| Сцена | Постройка |
| --- | --- |
| `red_alloy` | площадка 5×5; рычаг, пол, стена, потолок, внешний угол, лампа; потом ломают стену |
| `range` | плита 19×5, масштаб 0,5, без тени (площадка Create квадратная: `configure_base_plate(0, -7, 19)`, `remove_shadow`, показать слой 0); ряд `z`=1: рычаг `x`=0, пыль 1…17, индикатор 18; ряд `z`=3: то же с красным сплавом |
| `insulated` | красный `z`=1 и синий `z`=2 вплотную, `x` 1…3, рычаги `x`=0, лампы `x`=4; потом обе клетки `x`=2 заменяют красным сплавом |
| `faces` | камень под блоком, с запада и с севера; в блоке три провода; ломают западный |

Предметы: красный сплав получает `red_alloy`, `range`, `faces`; 16 изолированных получают `insulated`, `range`, `faces`. Подписи английские дословно из §5. Русские:

| Сцена | Заголовок | Подписи |
| --- | --- | --- |
| `red_alloy` | Провод из красного сплава | Провод ложится на пол, стены и потолок / Он огибает и внешние углы / Сломай блок под проводом, и провод выпадет |
| `range` | Дальность сигнала | Редстоуновая пыль гаснет через 15 блоков / Провод теряет один уровень за 17 блоков |
| `insulated` | Изолированные провода | Провода разных цветов не соединяются / Голый красный сплав соединяет их |
| `faces` | Шесть граней блока | В одном блоке помещается провод на каждой из шести граней / Ломается только тот провод, на который смотришь |

Английские заголовки: `Red Alloy Wire`, `Signal Range`, `Insulated Wires`, `Six Sides of a Block`.

- [ ] **Step 1: Написать тесты.** По сцене, на ключевых кадрах: `red_alloy` лампа горит, не горит, после слома стены при включённом рычаге не горит и провода стены нет; `range` у пыли 0, у провода 15; `insulated` горят (красная), (синяя), (обе от одного рычага); `faces` после слома остались `down` и `north`. Общие, для `every_scene()`:

```rust
#[test]
fn every_scene_lasts_fifteen_to_thirty_seconds() // total_time() в 300..=600, последний тик: finished()
#[test]
fn every_block_of_a_scene_is_known() // на каждом тике known() не None
#[test]
fn a_storyboard_never_lights_a_lamp_itself() // scene.live = None: lit, power, powered сцепления, RedstoneStrength и скорости не меняются у стоящих блоков ни на одном тике
#[test]
fn a_second_showing_and_a_rewind_are_the_same() // состояния мира на каждом 10-м тике: первый показ, begin(), seek_to с конца
#[test]
fn every_caption_is_in_both_languages() // .header и все .text_<n>; английский в lang равен тексту раскадровки; лишних ключей kubache_circuits.ponder.* нет
```

- [ ] **Step 2: Запустить, увидеть падение.** Expected: FAIL.
- [ ] **Step 3: Написать** постройки, раскадровки и тексты.
- [ ] **Step 4: Запустить** тесты мода. Expected: PASS. Собрать, снять по кадру каждой сцены, поправить камеру, если проводка закрыта.
- [ ] **Step 5: Commit** `Show the wires in Ponder`.

### Task 5: Сцены плиток

**Files:**
- Create: `circuits/scenes/gates.rs`
- Modify: `circuits/scenes/lib.rs`, `circuits/assets/kubache_circuits/lang/{en_us,ru_ru}.json`

**Interfaces:**
- Consumes: всё из задач 3 и 4, общие тесты `every_scene()`.
- Produces: `gates::{basics, and_or_xor, inverted, routing, timing, create}: Foreign`.

| Предметы | Сцены по порядку |
| --- | --- |
| OR, XOR | `gate_basics`, `gate_and_or_xor` |
| AND | `gate_basics`, `gate_and_or_xor`, `gate_create` |
| NOR, NAND, XNOR, NOT | `gate_basics`, `gate_inverted` |
| буфер, мультиплексор | `gate_basics`, `gate_routing` |
| импульс, повторитель | `gate_basics`, `gate_timing` |

| Сцена | Заголовок en / ru | Подписи en | Подписи ru |
| --- | --- | --- | --- |
| `gate_basics` | Using Logic Gates / Как работают плитки | A gate takes signals at its sides and gives one at its front / Turn it with a Wrench / Sneak and right-click with an empty hand to change its mode | Плитка принимает сигналы с боков и сзади, а отдаёт спереди / Поворачивай плитку ключом / Присядь и нажми ПКМ пустой рукой, чтобы сменить режим |
| `gate_and_or_xor` | AND, OR and XOR / AND, OR и XOR | AND needs both signals / OR needs any of them / XOR needs exactly one | AND ждёт оба сигнала / OR хватает любого / XOR нужен ровно один |
| `gate_inverted` | Inverted Gates / Плитки с отрицанием | NAND, NOR and XNOR answer the other way round / NOT gives a signal while it gets none / Looped through a repeater, it blinks | NAND, NOR и XNOR отвечают наоборот / NOT горит, пока на входе пусто / Замкни его через повторитель, и он замигает |
| `gate_routing` | Routing Signals / Куда пойдёт сигнал | A buffer lets a signal through one way only / A multiplexer picks one of two inputs | Буфер пропускает сигнал только вперёд / Мультиплексор выбирает один из двух входов |
| `gate_timing` | Pulses and Delays / Импульсы и задержки | A pulse former flashes once, however long the signal lasts / A repeater passes the signal on later; its mode sets the delay | Импульс вспыхивает один раз, сколько бы ни длился сигнал / Повторитель передаёт сигнал позже, задержку задаёт режим |
| `gate_create` | Gates and Create / Плитки и Create | Gates control Create's machines too / With both levers on, the clutch stops the shaft | Плитки управляют и механизмами Create / Оба рычага включены: сцепление останавливает вал |

Мигание: NOT и повторитель с режимом 4 (задержка 16), лампа меняется раз в 18 тиков, сцена показывает не меньше трёх вспышек. Повороты и режимы в `gate_basics` показаны на OR; щелчки рисует `show_controls` с `create:wrench` и с пустой рукой в приседе.

- [ ] **Step 1: Написать тесты** `gate_scenes_follow_the_truth_tables`: все четыре сочетания рычагов для шести плиток из двух сцен, ожидаемые лампы записаны таблицей в тесте; `not` горит только при 0. Отдельно: `a_turned_gate_lights_the_other_lamp`, `a_mode_switches_an_input_off`, `a_buffer_stops_a_signal_from_the_front`, `the_multiplexer_follows_its_choice`, `a_held_lever_gives_one_flash`, `three_repeaters_light_up_in_turn` (режимы 0, 4, 5: 2, 16 и 32 тика), `the_loop_blinks_three_times`, `the_shaft_stops_with_both_levers_and_starts_with_one`, `every_item_of_the_mod_has_a_scene` (28 предметов, порядок по таблицам задач 4 и 5).
- [ ] **Step 2: Запустить, увидеть падение.** Expected: FAIL.
- [ ] **Step 3: Написать** постройки, раскадровки и тексты.
- [ ] **Step 4: Запустить** тесты мода. Expected: PASS, общие тесты задачи 4 проходят для всех десяти сцен.
- [ ] **Step 5: Commit** `Show the gates in Ponder`.

### Task 6: Приёмка в игре и отчёт

**Files:**
- Modify: `docs/circuits-report.md` (раздел «Сцены Ponder»), `README.md`, `ASSETS.md` при новых файлах

- [ ] **Step 1: Полный прогон.** Одновременно: тесты ядра (`cargo test -q --manifest-path circuits/rules/Cargo.toml`), тесты Ponder, `python check.py`. Затем тесты Create, тесты мода и clippy для `create`, `circuits`, `circuit-scenes`. Expected: всё зелёное, предупреждений нет.
- [ ] **Step 2: Снимки** в игре: каждая из десяти сцен в двух ключевых кадрах, русский и английский язык, окно 854×480 с масштабом интерфейса 2.
- [ ] **Step 3: Управление**: перемотка по полосе вперёд и назад, повтор, соседняя сцена, режим опознания (клик по проводке открывает провод, который в ней лежит), выход клавишей.
- [ ] **Step 4: Create прежний.** Снимки `create:shaft`, `create:clutch` и `create:fluid_pipe` на одном и том же тике до и после: сравнить `tools/compare_shots.py`. Expected: 0 отличий вне анимации частиц.
- [ ] **Step 5: Цена.** Кадр p50 с закрытым Ponder до и после, кадр p50 с открытыми `range` и `gate_and_or_xor`. Малая сцена, профиль fast. Схемы мира после показа: `circuits_debug check` даёт `0 wrong`.
- [ ] **Step 6: Чистая сборка дерева.** `python compose.py --engine ../kubache-ponder --out ../circuits-clean-ponder`, сравнить `mods/circuits` и `mods/create-sunrise` с рабочими папками, удалить созданную папку.
- [ ] **Step 7: Отчёт и commit** `Report the Ponder scenes`. В отчёте: что проверено, что нет, и что на GitHub движок уходит первым.

Независимая проверка обеих веток: одна, после задачи 6.
