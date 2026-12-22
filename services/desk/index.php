<?php
/**
 * Capita Money – the front desk of an identity service: the door (ADR 0056).
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 *   GET  /v1/info                  the identity service's word, signed by it
 *   GET  /v1/face-models/<file>    the two pinned face models
 *   GET  /v1/desk/key              the desk's public key, for the identity service's configuration
 *   POST /v1/desk/start            a ticket with fresh nonces
 *   POST /v1/desk/moves            the steps of the face check
 *   POST /v1/desk/put              one sealed packet per ticket
 *   POST /v1/desk/answer           the sealed answer, once there is one
 *   POST /v1/desk/call             the identity service fetches and answers
 *   POST /v1/relay/put, …/take     the hand-over box between two devices (ADR 0025)
 *
 * It writes no log of its own.
 */

declare(strict_types=1);

ini_set('display_errors', '0');
require __DIR__ . '/desk.php';

/** Longest bodies, in bytes; everything else 16 KiB. */
const BODY = ['/v1/desk/put' => 262144, '/v1/desk/call' => 1048576];

function door(string $method, string $path): array|string
{
    $config = require (getenv('CAPITA_DESK_CONFIG') ?: __DIR__ . '/config.php');
    $most = BODY[$path] ?? 16384;
    $body = $method === 'GET' ? '' : (string) file_get_contents('php://input', false, null, 0, $most + 1);
    // The clock is read once everything is here: a slow upload arrives late.
    $desk = new Desk($config, time());
    if ($method === 'GET') {
        if (str_starts_with($path, '/v1/face-models/')) {
            return $desk->model(substr($path, strlen('/v1/face-models/')));
        }
        return match ($path) {
            '/v1/info' => $desk->info(),
            '/v1/desk/key' => $desk->key(),
            default => throw new Refused(404, 'not-found', 'no such address'),
        };
    }
    if (strlen($body) > $most) {
        throw new Refused(413, 'request', 'the request is too large');
    }
    $value = json_decode($body, true, 32);
    if (!is_array($value)) {
        throw new Refused(400, 'request', 'not JSON');
    }
    return match ($path) {
        '/v1/desk/start' => $desk->start($value),
        '/v1/desk/moves' => $desk->moves($value),
        '/v1/desk/put' => $desk->put($value, (string) ($_SERVER['REMOTE_ADDR'] ?? '')),
        '/v1/desk/answer' => $desk->answer($value),
        '/v1/desk/call' => $desk->call($value),
        '/v1/relay/put' => $desk->relay($value, true),
        '/v1/relay/take' => $desk->relay($value, false),
        default => throw new Refused(404, 'not-found', 'no such address'),
    };
}

// The app calls from its own origin; no cookies, no credentials, so any.
header('access-control-allow-origin: *');
header('access-control-allow-methods: GET, POST, OPTIONS');
header('access-control-allow-headers: content-type');
header('access-control-max-age: 600');
$method = $_SERVER['REQUEST_METHOD'] ?? 'GET';
if ($method === 'OPTIONS') {
    http_response_code(204);
    exit;
}
$path = (string) parse_url($_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH);
$at = strpos($path, '/v1/');
try {
    $answer = door($method, $at === false ? $path : substr($path, $at));
    if (is_string($answer)) {
        header('content-type: application/octet-stream');
        header('cache-control: public, max-age=31536000, immutable');
        header('content-length: ' . filesize($answer));
        readfile($answer);
        exit;
    }
    $status = 200;
} catch (Refused $why) {
    $status = $why->status;
    $answer = ['error' => $why->word, 'message' => $why->getMessage()];
} catch (Throwable $why) {
    $status = 500;
    $answer = ['error' => 'system', 'message' => 'the front desk failed'];
}
http_response_code($status);
header('content-type: application/json');
header('cache-control: no-store');
echo json_encode($answer === [] ? new stdClass() : $answer, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE);
