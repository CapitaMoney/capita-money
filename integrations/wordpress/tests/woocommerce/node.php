<?php
// SPDX-License-Identifier: AGPL-3.0-only
// A made-up node of the ledger: answers the two questions the shop asks from
// /shared/ledger.json (address => bytes, both hex), which shop.php writes.
$ask = json_decode(file_get_contents('php://input'), true);
$head = '0x' . str_repeat('77', 32);
$said = array('jsonrpc' => '2.0', 'id' => $ask['id'] ?? null);
if (file_exists('/shared/node-down')) {
    http_response_code(503);
    exit;
}
if (($ask['method'] ?? '') === 'chain_getFinalizedHead') {
    $said['result'] = $head;
} elseif (($ask['method'] ?? '') === 'state_getStorage' && $ask['params'][1] === $head) {
    $kept = json_decode((string) @file_get_contents('/shared/ledger.json'), true) ?: array();
    $value = $kept[substr($ask['params'][0], 2)] ?? null;
    $said['result'] = $value === null ? null : '0x' . $value;
} else {
    $said['error'] = array('code' => -32601, 'message' => 'not asked by the shop');
}
header('content-type: application/json');
echo json_encode($said);
