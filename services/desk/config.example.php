<?php
// Capita Money – front desk, example configuration: copy to config.php.
// SPDX-License-Identifier: AGPL-3.0-only
return [
    // Where the desk keeps its secret, the sealed packets and the answers:
    // a folder outside the web's root.
    'data' => __DIR__ . '/../desk-data',
    // The public key of the identity service's calls:
    // `capita-issuer issuer.toml desk` prints it ("caller").
    'caller' => '',
    // The two face models (services/face/fetch-models.sh models).
    'models' => __DIR__ . '/../desk-models',
];
