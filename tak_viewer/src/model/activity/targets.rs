//! The channel table can open before the atlas loads. Keep one entry per pair,
//! in search order, and check both sides against the bundled model in tests.
use std::{collections::HashMap, sync::OnceLock};

#[derive(Debug)]
pub struct Muscle {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub also: &'static str,
    /// Only the three erector spinae sites use a place instead of a structure.
    pub place: Option<usize>,
}

const fn m(id: &'static str, name: &'static str, group: &'static str, also: &'static str) -> Muscle {
    Muscle { id, name, group, also, place: None }
}

const fn back(level: usize, id: &'static str, name: &'static str, group: &'static str) -> Muscle {
    Muscle { place: Some(level), ..m(id, name, group, "") }
}

pub const ALL: &[Muscle] = &[
    m("rectus_femoris", "Rectus femoris", "Quads", ""),
    m("vastus_lateralis", "Vastus lateralis", "Quads", ""),
    m("vastus_medialis", "Vastus medialis", "Quads", ""),
    m("vastus_intermedius", "Vastus intermedius", "Quads", ""),
    m("biceps_femoris_long", "Biceps femoris, long head", "Hamstrings", ""),
    m("biceps_femoris_short", "Biceps femoris, short head", "Hamstrings", ""),
    m("semitendinosus", "Semitendinosus", "Hamstrings", ""),
    m("semimembranosus", "Semimembranosus", "Hamstrings", ""),
    m("gastrocnemius_medial", "Gastrocnemius, medial head", "Calves", ""),
    m("gastrocnemius_lateral", "Gastrocnemius, lateral head", "Calves", ""),
    m("soleus", "Soleus", "Calves", ""),
    m("tibialis_anterior", "Tibialis anterior", "Shins", ""),
    m("extensor_digitorum_longus", "Extensor digitorum longus", "Shins", ""),
    m("extensor_hallucis_longus", "Extensor hallucis longus", "Shins", ""),
    m("fibularis_longus", "Fibularis longus", "Peroneals", "peroneus"),
    m("fibularis_brevis", "Fibularis brevis", "Peroneals", "peroneus"),
    m("popliteus", "Popliteus", "Deep calf muscles", ""),
    m("tibialis_posterior", "Tibialis posterior", "Deep calf muscles", ""),
    m("flexor_digitorum_longus", "Flexor digitorum longus", "Deep calf muscles", ""),
    m("flexor_hallucis_longus", "Flexor hallucis longus", "Deep calf muscles", ""),
    m("plantaris", "Plantaris", "Deep calf muscles", ""),
    m("gluteus_maximus", "Gluteus maximus", "Glutes", ""),
    m("gluteus_medius", "Gluteus medius", "Glutes", ""),
    m("gluteus_minimus", "Gluteus minimus", "Glutes", ""),
    m("tensor_fasciae_latae", "Tensor fasciae latae", "Hip abductors", ""),
    m("adductor_longus", "Adductor longus", "Adductors", ""),
    m("adductor_brevis", "Adductor brevis", "Adductors", ""),
    m("adductor_magnus", "Adductor magnus", "Adductors", ""),
    m("gracilis", "Gracilis", "Adductors", ""),
    m("pectineus", "Pectineus", "Adductors", ""),
    m("iliacus", "Iliacus", "Hip flexors", ""),
    m("psoas_major", "Psoas major", "Hip flexors", ""),
    m("sartorius", "Sartorius", "Hip flexors", ""),
    m("piriformis", "Piriformis", "Deep hip rotators", ""),
    m("deep_hip_rotators", "Deep hip rotators", "Deep hip rotators", ""),
    m("rectus_abdominis", "Rectus abdominis", "Abs", ""),
    m("external_oblique", "External oblique", "Obliques", ""),
    m("internal_oblique", "Internal oblique", "Obliques", ""),
    back(0, "erector_spinae_lumbar", "Erector spinae, lower back (L4)", "Lumbar"),
    back(1, "erector_spinae_thoracic", "Erector spinae, upper back (T10)", "Thoracic"),
    back(2, "erector_spinae_cervical", "Erector spinae, neck (C4)", "Cervical"),
    m("deep_spinal_muscles", "Deep spinal muscles (multifidus group)", "Lower back", ""),
    m("serratus_posterior_inferior", "Serratus posterior inferior", "Lower back", ""),
    m("transversus_abdominis", "Transversus abdominis", "Deep core", ""),
    m("quadratus_lumborum", "Quadratus lumborum", "Deep core", ""),
    m("pelvic_floor", "Pelvic floor", "Deep core", ""),
    m("sternocleidomastoid", "Sternocleidomastoid", "Neck", ""),
    m("scalenes", "Scalene muscles", "Neck", ""),
    m("levator_scapulae", "Levator scapulae", "Neck", ""),
    m("splenius", "Splenius", "Neck", ""),
    m("semispinalis_capitis", "Semispinalis capitis", "Neck", ""),
    m("infrahyoid_muscles", "Infrahyoid muscles", "Neck", ""),
    m("trapezius_middle", "Trapezius, middle part", "Traps", ""),
    m("trapezius_lower", "Trapezius, lower part", "Traps", ""),
    m("trapezius_upper", "Trapezius, upper part", "Traps", ""),
    m("deltoid_anterior", "Deltoid, front part", "Shoulders", ""),
    m("deltoid_lateral", "Deltoid, middle part", "Shoulders", ""),
    m("deltoid_posterior", "Deltoid, rear part", "Shoulders", ""),
    m("latissimus_dorsi", "Latissimus dorsi", "Lats", ""),
    m("rhomboids", "Rhomboids", "Upper back", ""),
    m("teres_major", "Teres major", "Upper back", ""),
    m("pectoralis_major_clavicular", "Pectoralis major, clavicular part", "Chest", ""),
    m("pectoralis_major_sternocostal", "Pectoralis major, sternocostal part", "Chest", ""),
    m("pectoralis_major_abdominal", "Pectoralis major, abdominal part", "Chest", ""),
    m("pectoralis_minor", "Pectoralis minor", "Chest", ""),
    m("serratus_anterior", "Serratus anterior", "Serratus", ""),
    m("supraspinatus", "Supraspinatus", "Rotator cuff", ""),
    m("infraspinatus", "Infraspinatus", "Rotator cuff", ""),
    m("teres_minor", "Teres minor", "Rotator cuff", ""),
    m("subscapularis", "Subscapularis", "Rotator cuff", ""),
    m("biceps_brachii_long", "Biceps brachii, long head", "Biceps", ""),
    m("biceps_brachii_short", "Biceps brachii, short head", "Biceps", ""),
    m("coracobrachialis", "Coracobrachialis", "Biceps", ""),
    m("brachialis", "Brachialis", "Biceps", ""),
    m("triceps_long", "Triceps brachii, long head", "Triceps", ""),
    m("triceps_lateral", "Triceps brachii, lateral head", "Triceps", ""),
    m("triceps_medial", "Triceps brachii, medial head", "Triceps", ""),
    m("anconeus", "Anconeus", "Triceps", ""),
    m("pronator_teres", "Pronator teres", "Forearm flexors", ""),
    m("flexor_carpi_radialis", "Flexor carpi radialis", "Forearm flexors", ""),
    m("palmaris_longus", "Palmaris longus", "Forearm flexors", ""),
    m("flexor_carpi_ulnaris", "Flexor carpi ulnaris", "Forearm flexors", ""),
    m("flexor_digitorum_superficialis", "Flexor digitorum superficialis", "Forearm flexors", ""),
    m("flexor_digitorum_profundus", "Flexor digitorum profundus", "Forearm flexors", ""),
    m("flexor_pollicis_longus", "Flexor pollicis longus", "Forearm flexors", ""),
    m("pronator_quadratus", "Pronator quadratus", "Forearm flexors", ""),
    m("brachioradialis", "Brachioradialis", "Forearm extensors", ""),
    m("extensor_carpi_radialis_longus", "Extensor carpi radialis longus", "Forearm extensors", ""),
    m("extensor_carpi_radialis_brevis", "Extensor carpi radialis brevis", "Forearm extensors", ""),
    m("extensor_digitorum", "Extensor digitorum", "Forearm extensors", ""),
    m("extensor_carpi_ulnaris", "Extensor carpi ulnaris", "Forearm extensors", ""),
    m("supinator", "Supinator", "Forearm extensors", ""),
    m("thumb_extensors", "Long thumb muscles (abductor and extensors)", "Forearm extensors", ""),
    m("intercostals", "Intercostal muscles", "Intercostals", ""),
    m("abductor_hallucis", "Abductor hallucis", "Foot muscles", ""),
    m("flexor_digitorum_brevis", "Flexor digitorum brevis", "Foot muscles", ""),
    m("little_toe_muscles", "Little-toe muscles", "Foot muscles", ""),
    m("flexor_hallucis_brevis", "Flexor hallucis brevis", "Foot muscles", ""),
    m("adductor_hallucis", "Adductor hallucis", "Foot muscles", ""),
    m("extensor_hallucis_brevis", "Extensor hallucis brevis", "Foot muscles", ""),
    m("interossei_foot", "Interossei and lumbricals of the foot", "Foot muscles", ""),
    m("dorsal_interossei_foot", "Dorsal interossei of the foot", "Foot muscles", ""),
    m("thenar_muscles", "Thenar muscles", "Hand muscles", ""),
    m("adductor_pollicis", "Adductor pollicis", "Hand muscles", ""),
    m("hypothenar_muscles", "Hypothenar muscles", "Hand muscles", ""),
    m("interossei_hand", "Interossei of the hand", "Hand muscles", ""),
    m("lumbricals_hand", "Lumbricals of the hand", "Hand muscles", ""),
];

pub fn by_id(id: &str) -> Option<&'static Muscle> {
    static PAIRS: OnceLock<HashMap<&str, &Muscle>> = OnceLock::new();
    PAIRS.get_or_init(|| ALL.iter().map(|m| (m.id, m)).collect()).get(id).copied()
}

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub muscle: &'static Muscle,
    /// Same side order as the Anatomy panel.
    pub side: usize,
}

pub fn lookup(id: &str) -> Result<Target, String> {
    let unknown = || format!("연결된 근육을 찾지 못했어요. {id}");
    let (base, suffix) = id.rsplit_once('_').ok_or_else(unknown)?;
    let side = match suffix {
        "l" => 0,
        "r" => 1,
        _ => return Err(unknown()),
    };
    Ok(Target { muscle: by_id(base).ok_or_else(unknown)?, side })
}
