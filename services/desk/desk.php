<?php
/**
 * Capita Money – the front desk of an identity service (ADR 0056).
 * Copyright (C) 2026 Capita Money contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Runs on ordinary webspace (PHP 8.1 with sodium, no database) while the
 * computer that checks people is off, or stands at home behind a router.
 * It hands out signed tickets and steps, takes one sealed packet per
 * ticket, stamps the moment it arrived, and keeps it until the identity
 * service fetches it. It cannot open a packet: no name, no document, no
 * account number is readable here. The counterpart is
 * services/issuer/src/desk.rs; index.php is the door.
 */

declare(strict_types=1);

final class Refused extends Exception
{
    public function __construct(public int $status, public string $word, string $message)
    {
        parent::__construct($message);
    }
}

final class Desk
{
    private const TICKET = "capita/desk/ticket/v1\n";
    private const STEPS = "capita/desk/steps/v1\n";
    private const STAMP = "capita/desk/stamp/v1\n";
    private const CALL = "capita/desk/call/v1\n";
    /** Largest packet, sealed, in bytes: chip files without the photo and the phone's certificates. */
    private const MAX_PACKET = 131072;
    /** Packets handed over per call. */
    private const BATCH = 10;
    /** Answers kept, as a multiple of the packets that may wait: the oldest go first. */
    private const ANSWERS = 20;
    /** How far the clocks of desk and identity service may differ, in seconds. */
    private const CLOCKS = 300;
    /** The hand-over box (ADR 0025), as in services/issuer/src/relay.rs. */
    private const BOX_SECS = 600;
    private const MAX_WORD = 4096;
    private const MAX_SLOTS = 4;
    private const MAX_BOXES = 2000;

    private string $data;
    private string $secret;
    private string $public;

    /** `$config`: see config.example.php. `$now`: the clock, for the tests. */
    public function __construct(private array $config, private int $now)
    {
        $this->data = rtrim($config['data'], '/');
        foreach (['', '/waiting', '/answers', '/boxes'] as $folder) {
            if (!is_dir($this->data . $folder) && !@mkdir($this->data . $folder, 0700, true) && !is_dir($this->data . $folder)) {
                throw new Refused(500, 'system', 'the data folder cannot be made');
            }
        }
        // Should the folder lie inside the web's root after all.
        if (!is_file($this->data . '/.htaccess')) {
            file_put_contents($this->data . '/.htaccess', "Require all denied\n");
        }
        $pair = sodium_crypto_sign_seed_keypair($this->seed());
        $this->secret = sodium_crypto_sign_secretkey($pair);
        $this->public = sodium_crypto_sign_publickey($pair);
    }

    /** The desk's own secret: made once, by itself. A .php file, so that a web server never shows it. */
    private function seed(): string
    {
        $file = $this->data . '/seed.php';
        if (!is_file($file)) {
            $new = $file . '.' . bin2hex(random_bytes(8));
            $this->write($new, "<?php return '" . bin2hex(random_bytes(SODIUM_CRYPTO_SIGN_SEEDBYTES)) . "';\n");
            // Two first visitors at once: the first one's secret stays.
            @link($new, $file) || is_file($file) || rename($new, $file);
            @unlink($new);
        }
        $seed = (string) (include $file);
        if (!preg_match('/^[0-9a-f]{64}$/D', $seed)) {
            throw new Refused(500, 'system', 'the secret of the desk is broken');
        }
        return hex2bin($seed);
    }

    // ------------------------------------------------------------ files

    private function write(string $file, string $text): void
    {
        $new = $file . '.' . bin2hex(random_bytes(4)) . '~';
        if (@file_put_contents($new, $text) !== strlen($text) || !chmod($new, 0600) || !rename($new, $file)) {
            @unlink($new);
            throw new Refused(500, 'system', 'the desk cannot write');
        }
    }

    /** Runs `$do` alone: one request at a time counts and files. */
    private function alone(callable $do): mixed
    {
        $lock = fopen($this->data . '/lock', 'c');
        if ($lock === false || !flock($lock, LOCK_EX)) {
            throw new Refused(500, 'system', 'the desk cannot lock');
        }
        try {
            return $do();
        } finally {
            flock($lock, LOCK_UN);
            fclose($lock);
        }
    }

    private function files(string $folder): array
    {
        return array_values(array_filter(
            scandir("{$this->data}/$folder") ?: [],
            fn($name) => preg_match('/^[0-9a-f]{32}\.json$/D', $name) === 1,
        ));
    }

    /** `$names` of a folder, the oldest first. */
    private function oldest(string $folder, array $names): array
    {
        $time = [];
        foreach ($names as $name) {
            $time[$name] = (int) @filemtime("{$this->data}/$folder/$name");
        }
        asort($time);
        return array_keys($time);
    }

    private function sweep(string $folder, int $secs): void
    {
        foreach ($this->files($folder) as $name) {
            $file = "{$this->data}/$folder/$name";
            if ($this->now - (int) @filemtime($file) > $secs) {
                @unlink($file);
            }
        }
    }

    // ------------------------------------------------------------ signatures

    private function sign(string $tag, array $value): array
    {
        $text = json_encode($value, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR);
        return ['text' => $text, 'signature' => bin2hex(sodium_crypto_sign_detached($tag . $text, $this->secret))];
    }

    /** The text of a signed word, or a refusal. */
    private function read(string $tag, mixed $signed, string $key): array
    {
        $text = is_array($signed) ? ($signed['text'] ?? null) : null;
        $signature = is_array($signed) ? ($signed['signature'] ?? null) : null;
        if (!is_string($text) || !is_string($signature) || !preg_match('/^[0-9a-f]{128}$/D', $signature)
            || !sodium_crypto_sign_verify_detached(hex2bin($signature), $tag . $text, $key)) {
            throw new Refused(403, 'signature', 'the signature does not hold');
        }
        $value = json_decode($text, true);
        if (!is_array($value)) {
            throw new Refused(400, 'request', 'not JSON');
        }
        return $value;
    }

    // ------------------------------------------------------------ the identity service's word

    /** What the identity service last said about itself; refuses when nobody comes for the packets any more. */
    private function word(): array
    {
        $kept = json_decode((string) @file_get_contents($this->data . '/word.json'), true);
        $word = is_array($kept) ? json_decode((string) ($kept['text'] ?? ''), true) : null;
        if (!is_array($word) || !is_array($word['queue'] ?? null) || (int) ($word['queue']['until'] ?? 0) <= $this->now) {
            throw new Refused(503, 'closed', 'no verification at the moment; please try again tomorrow');
        }
        $word['signed'] = $kept;
        return $word;
    }

    public function info(): array
    {
        return $this->word();
    }

    /** The file of a face model, by a name the identity service listed. */
    public function model(string $name): string
    {
        foreach ($this->word()['faceCheck']['models'] ?? [] as $model) {
            if (($model['file'] ?? null) === $name && basename($name) === $name && isset($this->config['models'])) {
                $file = rtrim($this->config['models'], '/') . '/' . $name;
                if (is_file($file)) {
                    return $file;
                }
            }
        }
        throw new Refused(404, 'not-found', 'no such model');
    }

    public function key(): array
    {
        return ['key' => bin2hex($this->public)];
    }

    // ------------------------------------------------------------ the phone

    /** A ticket: fresh nonces for one check. Nothing is kept. */
    public function start(array $ask): array
    {
        $word = $this->word();
        $hash = $ask['ask'] ?? null;
        if (!is_string($hash) || !preg_match('/^[0-9a-f]{64}$/D', $hash)) {
            throw new Refused(400, 'request', 'ask: 32 bytes in hexadecimal');
        }
        $this->sweep('waiting', (int) $word['queue']['wait']);
        $this->sweep('answers', (int) $word['queue']['answerKept']);
        // Said now, not after the person did the whole check.
        if (count($this->files('waiting')) >= (int) $word['queue']['most']) {
            throw new Refused(503, 'busy', 'too many verifications are waiting; please try again tomorrow');
        }
        $ticket = [
            'session' => bin2hex(random_bytes(16)),
            'nonce' => base64_encode(random_bytes(32)),
            'chipNonce' => base64_encode(random_bytes(8)),
            'ask' => $hash,
            'at' => $this->now,
        ];
        return [
            'session' => $ticket['session'],
            'nonce' => $ticket['nonce'],
            'chipNonce' => $ticket['chipNonce'],
            'validSeconds' => (int) $word['queue']['sessionSeconds'],
            'ticket' => $this->sign(self::TICKET, $ticket),
        ];
    }

    private function ticket(array $body, array $word): array
    {
        $ticket = $this->read(self::TICKET, $body['ticket'] ?? null, $this->public);
        if ($this->now - (int) $ticket['at'] > (int) $word['queue']['sessionSeconds']) {
            throw new Refused(410, 'session', 'this check took too long; start again');
        }
        return $ticket;
    }

    /** The steps of the face check: movements at random, never the same twice in a row, one blink. */
    public function moves(array $body): array
    {
        $word = $this->word();
        $ticket = $this->ticket($body, $word);
        $steps = [];
        $moves = ['left', 'right', 'up', 'down'];
        for ($i = 0; $i < min(8, (int) ($word['faceCheck']['moves'] ?? 2)); $i++) {
            $left = array_values(array_diff($moves, [end($steps)]));
            $steps[] = $left[random_int(0, count($left) - 1)];
        }
        if ($word['faceCheck']['blink'] ?? false) {
            array_splice($steps, random_int(0, count($steps)), 0, ['blink']);
        }
        return [
            'steps' => $steps,
            'validSeconds' => (int) $word['queue']['stepsSeconds'],
            'signed' => $this->sign(self::STEPS, [
                'session' => $ticket['session'], 'steps' => implode(',', $steps), 'at' => $this->now,
            ]),
        ];
    }

    /** Takes a sealed packet in: one per ticket. */
    public function put(array $body, string $address): array
    {
        $word = $this->word();
        $ticket = $this->ticket($body, $word);
        $session = $ticket['session'];
        $steps = $body['steps'] ?? null;
        if ($steps !== null) {
            $asked = $this->read(self::STEPS, $steps, $this->public);
            if ($asked['session'] !== $session) {
                throw new Refused(400, 'request', 'the steps belong to another check');
            }
            if ($this->now - (int) $asked['at'] > (int) $word['queue']['stepsSeconds']) {
                throw new Refused(409, 'challenge', 'the steps were asked for too long ago; ask for new ones');
            }
        }
        $sealed = $body['sealed'] ?? null;
        $bytes = is_string($sealed) ? base64_decode($sealed, true) : false;
        if ($bytes === false || strlen($bytes) < 82) {
            throw new Refused(400, 'request', 'sealed: base64');
        }
        if (strlen($bytes) > self::MAX_PACKET) {
            throw new Refused(413, 'request', 'the packet is too large');
        }
        return $this->alone(function () use ($word, $session, $body, $steps, $bytes, $address) {
            $file = "{$this->data}/waiting/$session.json";
            if (is_file($file) || is_file("{$this->data}/answers/$session.json")) {
                throw new Refused(409, 'session', 'this check was sent already');
            }
            if (count($this->files('waiting')) >= (int) $word['queue']['most']) {
                throw new Refused(503, 'busy', 'too many verifications are waiting; please try again tomorrow');
            }
            $this->count($address, (int) $word['queue']['perAddress']);
            $this->write($file, json_encode([
                'session' => $session,
                'ticket' => $this->only($body['ticket']),
                'steps' => $steps === null ? null : $this->only($steps),
                'sealed' => base64_encode($bytes),
                'stamp' => $this->sign(self::STAMP, [
                    'session' => $session, 'packet' => hash('sha256', $bytes), 'at' => $this->now,
                ]),
            ], JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR));
            return ['at' => $this->now];
        });
    }

    private function only(array $signed): array
    {
        return ['text' => $signed['text'], 'signature' => $signed['signature']];
    }

    /**
     * Counts what an address left today. Kept: a hash under a key that is
     * thrown away with the day – no address, and none can be tested later.
     */
    private function count(string $address, int $limit): void
    {
        if ($limit === 0) {
            return;
        }
        $raw = (string) @inet_pton($address);
        if (str_starts_with($raw, str_repeat("\0", 10) . "\xff\xff")) {
            $raw = substr($raw, 12); // an IPv4 address in IPv6 clothes
        }
        // One household has a whole /64 of IPv6 addresses, and one customer
        // often a /48: that has room for sixteen households.
        $limits = strlen($raw) === 16
            ? [substr($raw, 0, 8) => $limit, substr($raw, 0, 6) => 16 * $limit]
            : [$raw => $limit];
        $day = intdiv($this->now, 86400);
        $file = $this->data . '/count.json';
        $kept = json_decode((string) @file_get_contents($file), true);
        if (!is_array($kept) || ($kept['day'] ?? null) !== $day) {
            $kept = ['day' => $day, 'key' => bin2hex(random_bytes(32)), 'count' => []];
        }
        foreach ($limits as $who => $most) {
            $name = hash_hmac('sha256', (string) $who, $kept['key']);
            $count = (int) ($kept['count'][$name] ?? 0);
            if ($count >= $most) {
                throw new Refused(429, 'address', 'too many verifications from this connection today; please try again tomorrow');
            }
            $kept['count'][$name] = $count + 1;
        }
        $this->write($file, json_encode($kept, JSON_THROW_ON_ERROR));
    }

    /** The sealed answer, once there is one. `done`: the phone has it, forget it. */
    public function answer(array $body): array
    {
        $session = $body['session'] ?? null;
        if (!is_string($session) || !preg_match('/^[0-9a-f]{32}$/D', $session)) {
            throw new Refused(400, 'request', 'session: 16 bytes in hexadecimal');
        }
        $file = "{$this->data}/answers/$session.json";
        $answer = json_decode((string) @file_get_contents($file), true);
        if (is_array($answer)) {
            if (($body['done'] ?? false) === true) {
                @unlink($file);
            }
            return ['state' => 'done', 'sealed' => $answer['sealed']];
        }
        if (is_file("{$this->data}/waiting/$session.json")) {
            return ['state' => 'waiting'];
        }
        return ['state' => 'gone'];
    }

    // ------------------------------------------------------------ the identity service

    /** One call: takes its word and its answers, hands over what waits. */
    public function call(array $body): array
    {
        $caller = strtolower($this->config['caller']);
        if (!preg_match('/^[0-9a-f]{64}$/D', $caller)) {
            throw new Refused(500, 'system', 'caller is not set');
        }
        $call = $this->read(self::CALL, $body, hex2bin($caller));
        if (($call['desk'] ?? null) !== bin2hex($this->public) || abs($this->now - (int) ($call['at'] ?? 0)) > self::CLOCKS) {
            throw new Refused(403, 'signature', 'a call to another desk, or of another time');
        }
        return $this->alone(function () use ($call) {
            if (is_array($call['word'] ?? null)) {
                $this->write($this->data . '/word.json', json_encode($this->only($call['word']), JSON_THROW_ON_ERROR));
            }
            foreach ($call['answers'] ?? [] as $answer) {
                $session = (string) ($answer['session'] ?? '');
                $file = "{$this->data}/waiting/$session.json";
                if (!preg_match('/^[0-9a-f]{32}$/D', $session) || !is_file($file)) {
                    continue;
                }
                $this->write("{$this->data}/answers/$session.json", json_encode(['sealed' => $answer['sealed'] ?? null], JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR));
                unlink($file);
            }
            $queue = $this->word()['queue'];
            $answers = $this->oldest('answers', $this->files('answers'));
            foreach (array_slice($answers, 0, max(0, count($answers) - self::ANSWERS * (int) $queue['most'])) as $name) {
                @unlink("{$this->data}/answers/$name");
            }
            $this->sweep('waiting', (int) $queue['wait']);
            $this->sweep('answers', (int) $queue['answerKept']);
            $this->sweep('boxes', self::BOX_SECS);
            $skip = array_flip(array_filter($call['skip'] ?? [], 'is_string'));
            $packets = [];
            $files = array_filter($this->files('waiting'), fn($name) => !isset($skip[substr($name, 0, 32)]));
            foreach (array_slice($this->oldest('waiting', $files), 0, self::BATCH) as $name) {
                $packet = json_decode((string) file_get_contents("{$this->data}/waiting/$name"), true);
                if (is_array($packet)) {
                    $packets[] = $packet;
                }
            }
            return ['packets' => $packets];
        });
    }

    // ------------------------------------------------------------ the hand-over box between two devices (ADR 0025)

    public function relay(array $body, bool $put): array
    {
        $box = strtolower((string) preg_replace('/^0x/', '', (string) ($body['box'] ?? '')));
        $slot = (string) ($body['slot'] ?? '');
        if (!preg_match('/^[0-9a-f]{32}$/D', $box) || !preg_match('/^[a-z]{1,16}$/D', $slot)) {
            throw new Refused(400, 'request', 'box: 16 bytes in hexadecimal; slot: 1 to 16 small letters');
        }
        $data = $body['data'] ?? null;
        if ($put && (!is_string($data) || strlen($data) > self::MAX_WORD)) {
            throw new Refused(400, 'request', 'data: a word of at most ' . self::MAX_WORD . ' bytes');
        }
        return $this->alone(function () use ($box, $slot, $data, $put) {
            $file = "{$this->data}/boxes/$box.json";
            $kept = json_decode((string) @file_get_contents($file), true);
            if (!is_array($kept) || $this->now - (int) $kept['opened'] >= self::BOX_SECS) {
                $kept = ['opened' => $this->now, 'slots' => []];
                if ($put) {
                    $this->sweep('boxes', self::BOX_SECS);
                    if (count($this->files('boxes')) >= self::MAX_BOXES) {
                        throw new Refused(503, 'busy', 'too many hand-overs open; try again later');
                    }
                }
            }
            if ($put) {
                if (!isset($kept['slots'][$slot]) && count($kept['slots']) >= self::MAX_SLOTS) {
                    throw new Refused(400, 'request', 'box full');
                }
                $kept['slots'][$slot] = $data;
                $this->write($file, json_encode($kept, JSON_THROW_ON_ERROR));
                return [];
            }
            $word = $kept['slots'][$slot] ?? null;
            if ($word !== null) {
                unset($kept['slots'][$slot]);
                $this->write($file, json_encode($kept, JSON_THROW_ON_ERROR));
            }
            return ['data' => $word];
        });
    }
}
