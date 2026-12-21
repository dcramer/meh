use super::File;

pub const FROM: &str = "https://huggingface.co/FluidInference/nemotron-labs-unified-asr-0.6b-coreml/resolve/bd13ddde81d3134719c520845346b3252daf3175/coreml";

pub const FILES: [File; 16] = [
    File {
        path: "nemotron_unified_encoder_streaming_70_7_7_int8.mlmodelc/weights/weight.bin",
        sum: "0a51914933f49dd8ea23f8f6bc08eb0eab4b797a6a4723d414f104c6a845872a",
        bytes: 594_465_920,
    },
    File {
        path: "nemotron_unified_encoder_streaming_70_7_7_int8.mlmodelc/model.mil",
        sum: "1beedeeb4cdddd475b4dc668ecb2a1f1d5feab461e3c96699ee50f1e72642d9c",
        bytes: 913_716,
    },
    File {
        path: "nemotron_unified_encoder_streaming_70_7_7_int8.mlmodelc/metadata.json",
        sum: "85ce96ff37bbe891c1ae0f0f7253437476b0c00a928294368e19a5a2171a1ee3",
        bytes: 3_394,
    },
    File {
        path: "nemotron_unified_encoder_streaming_70_7_7_int8.mlmodelc/coremldata.bin",
        sum: "7a9c2a50824b0537002362ee4ed4be3e20a9c185c932104cc82756ce43f3fc9a",
        bytes: 559,
    },
    File {
        path: "nemotron_unified_encoder_streaming_70_7_7_int8.mlmodelc/analytics/coremldata.bin",
        sum: "193756241d6982c7e9b26063f278af485aaa07445ce41d11449ed5dbe1a7cfb9",
        bytes: 243,
    },
    File {
        path: "nemotron_unified_decoder.mlmodelc/weights/weight.bin",
        sum: "ba1e400896aa4ba2e6fa989322401c38948a0c82cbc94d54bc7d2324d4a1acab",
        bytes: 18_360_832,
    },
    File {
        path: "nemotron_unified_decoder.mlmodelc/model.mil",
        sum: "9c89bbd4cc33f55e3a04526e8f17e1dd6952fe2720c65bd61692dd4dec8a0349",
        bytes: 13_106,
    },
    File {
        path: "nemotron_unified_decoder.mlmodelc/metadata.json",
        sum: "70664a31626b36eda11becaa4b3b378efb7d368405b3eedb075cc4b5fa46f11e",
        bytes: 3_445,
    },
    File {
        path: "nemotron_unified_decoder.mlmodelc/coremldata.bin",
        sum: "9f5ae02afe1022a82c0cddbf3a48ceca947e9e34c33b28b3ce216dbe0b8297ad",
        bytes: 564,
    },
    File {
        path: "nemotron_unified_decoder.mlmodelc/analytics/coremldata.bin",
        sum: "93b62b4a28bf99a52f496dff2b25022d907ded1918936490ed83f0493edbd01b",
        bytes: 243,
    },
    File {
        path: "nemotron_unified_joint_decision_single_step.mlmodelc/weights/weight.bin",
        sum: "2b69d8d77dbd0b57f949a2ca705ff49c179a65c241241a98bb16fa5a4e6e6acc",
        bytes: 7_384_000,
    },
    File {
        path: "nemotron_unified_joint_decision_single_step.mlmodelc/model.mil",
        sum: "6885efe2bffe960ac1220d89d6dca61e4eb5c09e454fcc8250d8cace3ab13fa5",
        bytes: 9_613,
    },
    File {
        path: "nemotron_unified_joint_decision_single_step.mlmodelc/metadata.json",
        sum: "7cfe900ed38b8e564809b0972801741af1e93a267d491cf8a6b0e246b28c38c2",
        bytes: 3_262,
    },
    File {
        path: "nemotron_unified_joint_decision_single_step.mlmodelc/coremldata.bin",
        sum: "8148c3f4980957565f5bbe05cff27f20c38f9e79b23c3bac19c0c218901c92ec",
        bytes: 560,
    },
    File {
        path: "nemotron_unified_joint_decision_single_step.mlmodelc/analytics/coremldata.bin",
        sum: "07dc3bb72c56aa7aa0e43173a4f89bf8474f28b110395a4123b266ace6526794",
        bytes: 243,
    },
    File {
        path: "vocab.json",
        sum: "09ae4e49089dd601216ec052dd8bbd474a3709db6e332478ce6a54e47da2ad22",
        bytes: 67_489,
    },
];
