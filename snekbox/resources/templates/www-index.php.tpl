<?php
function escapeLocalhost($value): string
{
    return htmlspecialchars((string) $value, ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8');
}

function localhostProject(string $directory, array $segments): ?array
{
    $group = count($segments) > 1 ? $segments[0] : '';
    if (is_file($directory . '/artisan') && is_file($directory . '/public/index.php')) {
        $type = 'Laravel';
        $segments[] = 'public';
    } elseif (is_file($directory . '/index.php') || is_file($directory . '/index.html') || is_file($directory . '/index.htm')) {
        $type = is_file($directory . '/wp-load.php') ? 'WordPress' : (is_file($directory . '/index.php') ? 'PHP' : 'HTML');
    } elseif (is_file($directory . '/public/index.php')) {
        $type = 'PHP';
        $segments[] = 'public';
    } else {
        return null;
    }

    return [
        'name' => basename($directory),
        'group' => $group,
        'type' => $type,
        'url' => '/' . implode('/', array_map('rawurlencode', $segments)) . '/',
    ];
}

function localhostDirectories(string $directory): Generator
{
    $ignored = ['vendor', 'node_modules', 'toolv2', 'phpmyadmin'];
    foreach (@scandir($directory) ?: [] as $name) {
        if ($name[0] === '.' || in_array(strtolower($name), $ignored, true)) {
            continue;
        }

        $path = $directory . DIRECTORY_SEPARATOR . $name;
        if (is_dir($path) && !is_link($path) && realpath($path) === $path) {
            yield $name => $path;
        }
    }
}

$root = realpath(__DIR__) ?: __DIR__;
$workspace = dirname($root);
$environment = is_file($workspace . '/snekbox.json') ? 'SnekBox' : (is_file($workspace . '/laragon.exe') ? 'Laragon' : 'Localhost');
$server = strtok($_SERVER['SERVER_SOFTWARE'] ?? 'PHP', ' ') ?: 'PHP';
$extensions = ['mysqli', 'pdo_mysql', 'mbstring', 'openssl', 'curl', 'gd', 'zip', 'intl', 'fileinfo'];
$projects = [];

foreach (localhostDirectories($root) as $name => $directory) {
    $project = localhostProject($directory, [$name]);
    if ($project !== null) {
        $projects[] = $project;
        continue;
    }

    foreach (localhostDirectories($directory) as $child => $childDirectory) {
        $project = localhostProject($childDirectory, [$name, $child]);
        if ($project !== null) {
            $projects[] = $project;
        }
    }
}

usort($projects, static function (array $left, array $right): int {
    return strnatcasecmp($left['name'], $right['name']) ?: strnatcasecmp($left['group'], $right['group']);
});
?><!doctype html>
<html class="localhost" lang="vi">
<head class="localhost__head">
    <meta class="localhost__meta" charset="utf-8">
    <meta class="localhost__meta" name="viewport" content="width=device-width, initial-scale=1">
    <meta class="localhost__meta" name="description" content="Thông tin máy chủ cục bộ và danh sách dự án trên máy.">
    <title class="localhost__title"><?= escapeLocalhost($environment) ?> · Không gian phát triển</title>
    <style class="localhost__styles">
        .localhost {
            color-scheme: light;
            background: #f8f8f5;
            color: #20212a;
            font: 400 clamp(14px, 1.3vw, 16px)/1.55 "Segoe UI", system-ui, sans-serif;
            --surface: #fff;
            --border: #e3e3ec;
            --muted: #595b69;
            --accent: #4f39c9;
            --radius: 1.35rem;
        }

        .localhost__body {
            margin: 0;
        }

        .localhost__shell {
            box-sizing: border-box;
            max-inline-size: 77rem;
            margin-inline: auto;
            padding-inline: clamp(1rem, 5vw, 4rem);
        }

        .masthead {
            display: flex;
            align-items: center;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: .75rem 1.5rem;
            padding-block: clamp(1rem, 3vw, 1.9rem);
            border-block-end: 1px solid var(--border);
        }

        .masthead__brand {
            display: inline-flex;
            gap: .65rem;
            align-items: center;
            color: inherit;
            font-weight: 750;
            letter-spacing: -.02em;
            text-decoration: none;
        }

        .masthead__mark {
            display: grid;
            place-items: center;
            padding: .4rem .55rem;
            background: #221c39;
            color: #eeeaff;
            border-radius: .58rem;
            font: 700 clamp(12px, 1.2vw, 14px)/1.5 Consolas, monospace;
        }

        .masthead__status {
            display: inline-flex;
            align-items: center;
            gap: .48rem;
            color: #235742;
            background: #e7f3eb;
            border-radius: 2rem;
            padding: .3rem .75rem;
            font-size: clamp(12px, 1vw, 13px);
            font-weight: 650;
        }

        .masthead__status::before {
            content: "";
            display: inline-block;
            border: .22rem solid #278658;
            border-radius: 50%;
        }

        .welcome {
            display: flex;
            flex-wrap: wrap;
            align-items: center;
            gap: clamp(1.35rem, 4.5vw, 4.5rem);
            padding-block: clamp(2rem, 6vw, 5.25rem) clamp(2rem, 5vw, 4.5rem);
        }

        .welcome__content {
            flex: 1.4 1 22rem;
            min-inline-size: 0;
        }

        .welcome__label {
            display: inline-block;
            margin: 0 0 .9rem;
            color: var(--accent);
            font: 650 clamp(11px, 1vw, 13px)/1.4 Consolas, monospace;
            letter-spacing: .06em;
        }

        .welcome__title {
            max-inline-size: 13ch;
            margin: 0;
            font-size: clamp(36px, 5.5vw, 76px);
            font-weight: 740;
            line-height: 1.03;
            letter-spacing: -.065em;
            text-wrap: balance;
        }

        .welcome__desc {
            max-inline-size: 40ch;
            margin: 1rem 0 1.45rem;
            color: var(--muted);
            font-size: clamp(15px, 1.55vw, 19px);
        }

        .welcome__action {
            display: inline-flex;
            align-items: center;
            gap: .7rem;
            padding: .7rem 1rem;
            background: var(--accent);
            border-radius: .65rem;
            color: #fff;
            font-weight: 660;
            text-decoration: none;
        }

        .welcome__actions {
            display: flex;
            flex-wrap: wrap;
            gap: .55rem;
        }

        .welcome__action:hover {
            background: #3826a4;
        }

        .welcome__action--secondary {
            border: 1px solid var(--border);
            background: var(--surface);
            color: var(--accent);
        }

        .welcome__action--secondary:hover {
            background: #efebff;
        }

        .runtime {
            flex: 1 1 18rem;
            min-inline-size: 0;
            padding: clamp(1.1rem, 3vw, 2rem);
            border: 1px solid #342851;
            border-radius: var(--radius);
            background: radial-gradient(ellipse at 100% 0%, #493277 0%, #292044 42%, #201b34 76%);
            color: #fff;
            box-shadow: 0 1.1rem 2.5rem #261c3a18;
        }

        .runtime__header {
            display: flex;
            flex-wrap: wrap;
            align-items: baseline;
            justify-content: space-between;
            gap: .35rem .75rem;
            padding-block-end: .75rem;
            border-block-end: 1px solid #ffffff30;
        }

        .runtime__title {
            margin: 0;
            font-size: clamp(14px, 1.25vw, 16px);
            font-weight: 680;
        }

        .runtime__label {
            color: #dfd3ff;
            font: 500 clamp(11px, 1vw, 13px)/1.5 Consolas, monospace;
        }

        .runtime__version {
            margin: .75rem 0 1rem;
            font-size: clamp(32px, 4.6vw, 56px);
            line-height: 1.1;
            font-weight: 700;
            letter-spacing: -.055em;
        }

        .runtime__facts {
            display: grid;
            gap: .6rem;
            margin: 0;
        }

        .runtime__row {
            display: flex;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: .15rem 1rem;
        }

        .runtime__key {
            color: #e2d9f7;
            font-size: clamp(12px, 1.1vw, 14px);
        }

        .runtime__value {
            min-inline-size: 0;
            margin: 0;
            overflow-wrap: anywhere;
            font: 500 clamp(12px, 1.1vw, 14px)/1.55 Consolas, monospace;
        }

        .projects {
            scroll-margin-block-start: 1rem;
        }

        .projects__header {
            display: flex;
            align-items: end;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: .75rem 1.5rem;
            padding-block-end: 1rem;
        }

        .projects__title {
            margin: 0;
            font-size: clamp(24px, 3vw, 36px);
            letter-spacing: -.045em;
            line-height: 1.1;
        }

        .projects__count {
            margin: .35rem 0 0;
            color: var(--muted);
            font-size: clamp(13px, 1.2vw, 15px);
        }

        .projects__search {
            flex: 0 1 21rem;
            min-inline-size: 0;
        }

        .projects__search-label {
            display: block;
            margin-block-end: .3rem;
            color: var(--muted);
            font-size: clamp(12px, 1.1vw, 14px);
        }

        .projects__input {
            box-sizing: border-box;
            inline-size: 100%;
            padding: .68rem .8rem;
            border: 1px solid #cac9d7;
            border-radius: .65rem;
            background: var(--surface);
            color: #20212a;
            font: inherit;
        }

        .projects__grid {
            display: grid;
            grid-template-columns: repeat(auto-fit, minmax(min(100%, 17rem), 1fr));
            gap: .75rem;
            padding: 0;
            margin: 0;
            list-style: none;
        }

        .projects__empty {
            margin: 0;
            padding: clamp(1rem, 3vw, 1.6rem);
            border: 1px dashed #cbc8dd;
            border-radius: var(--radius);
            background: #f1f0f9;
            color: var(--muted);
        }

        .projects__more {
            margin-block-start: .85rem;
            padding: .6rem .9rem;
            border: 1px solid var(--border);
            border-radius: .65rem;
            background: var(--surface);
            color: var(--accent);
            font: inherit;
            font-weight: 660;
            cursor: pointer;
        }

        .projects__more:hover {
            background: #efebff;
        }

        .project {
            min-inline-size: 0;
        }

        .project__link {
            display: grid;
            grid-template-columns: 1fr auto;
            align-items: start;
            gap: .3rem .8rem;
            box-sizing: border-box;
            min-block-size: 100%;
            padding: 1rem;
            border: 1px solid var(--border);
            border-radius: .88rem;
            background: var(--surface);
            color: inherit;
            text-decoration: none;
        }

        .project__link:hover {
            border-color: #a69bdc;
            background: #fbfaff;
        }

        .project__name {
            align-self: center;
            overflow-wrap: anywhere;
            font-weight: 680;
        }

        .project__type {
            padding: .16rem .46rem;
            border-radius: .38rem;
            background: #efebff;
            color: #49369e;
            font-size: clamp(11px, 1vw, 12px);
            font-weight: 660;
        }

        .project__path {
            overflow-wrap: anywhere;
            color: var(--muted);
            font-size: clamp(12px, 1.1vw, 13px);
        }

        .project__arrow {
            justify-self: end;
            color: var(--accent);
        }

        .diagnostics {
            margin-block: 1.5rem 0;
            padding-block: .8rem;
            border-block: 1px solid var(--border);
        }

        .diagnostics__summary {
            color: #373249;
            cursor: pointer;
            font-weight: 650;
        }

        .diagnostics__extensions {
            display: flex;
            flex-wrap: wrap;
            gap: .45rem;
            padding: 0;
            margin: .8rem 0 .25rem;
            list-style: none;
        }

        .diagnostics__extension {
            padding: .28rem .55rem;
            border-radius: .45rem;
            background: #e7f3eb;
            color: #235742;
            font: 500 clamp(11px, 1.05vw, 13px)/1.5 Consolas, monospace;
        }

        .diagnostics__extension--off {
            background: #eeedf2;
            color: #575567;
        }

        .localhost__footer {
            display: flex;
            justify-content: space-between;
            flex-wrap: wrap;
            gap: .35rem 1rem;
            padding-block: 1rem 1.5rem;
            color: var(--muted);
            font-size: clamp(12px, 1.05vw, 13px);
        }

        .localhost__footer-path {
            overflow-wrap: anywhere;
        }

        :is(.masthead__brand, .welcome__action, .projects__input, .projects__more, .project__link, .diagnostics__summary):focus-visible {
            outline: 2px solid var(--accent);
            outline-offset: 3px;
        }
    </style>
</head>
<body class="localhost__body">
    <div class="localhost__shell">
        <header class="masthead">
            <a class="masthead__brand" href="/">
                <span class="masthead__mark" aria-hidden="true">&gt;_</span>
                <span class="masthead__name"><?= escapeLocalhost($environment) ?></span>
            </a>
            <span class="masthead__status">Máy chủ đang chạy</span>
        </header>

        <main class="localhost__main">
            <section class="welcome" aria-labelledby="welcome-title">
                <div class="welcome__content">
                    <p class="welcome__label">127.0.0.1 / LOCALHOST</p>
                    <h1 class="welcome__title" id="welcome-title">Không gian phát triển của bạn.</h1>
                    <p class="welcome__desc">Mở dự án trên máy và xem cấu hình PHP đang phục vụ trang này.</p>
                    <div class="welcome__actions">
                        <a class="welcome__action" href="#projects">Xem dự án <span class="welcome__arrow" aria-hidden="true">↓</span></a>
                        <?php if ($environment === 'SnekBox' && is_file($workspace . '/bin/phpmyadmin/index.php')): ?>
                            <a class="welcome__action welcome__action--secondary" href="/phpmyadmin/">phpMyAdmin <span class="welcome__arrow" aria-hidden="true">↗</span></a>
                        <?php endif; ?>
                    </div>
                </div>

                <aside class="runtime" aria-labelledby="runtime-title">
                    <div class="runtime__header">
                        <h2 class="runtime__title" id="runtime-title">Môi trường hiện tại</h2>
                        <span class="runtime__label"><?= escapeLocalhost($environment) ?></span>
                    </div>
                    <p class="runtime__version">PHP <?= escapeLocalhost(PHP_VERSION) ?></p>
                    <dl class="runtime__facts">
                        <div class="runtime__row">
                            <dt class="runtime__key">Máy chủ web</dt>
                            <dd class="runtime__value"><?= escapeLocalhost($server) ?></dd>
                        </div>
                        <div class="runtime__row">
                            <dt class="runtime__key">PHP SAPI</dt>
                            <dd class="runtime__value"><?= escapeLocalhost(PHP_SAPI) ?></dd>
                        </div>
                        <div class="runtime__row">
                            <dt class="runtime__key">Giới hạn bộ nhớ</dt>
                            <dd class="runtime__value"><?= escapeLocalhost(ini_get('memory_limit')) ?></dd>
                        </div>
                    </dl>
                </aside>
            </section>

            <section class="projects" id="projects" aria-labelledby="projects-title">
                <div class="projects__header">
                    <div class="projects__heading">
                        <h2 class="projects__title" id="projects-title">Dự án cục bộ</h2>
                        <p class="projects__count" id="project-count" aria-live="polite"><?= count($projects) ?> dự án</p>
                    </div>
                    <?php if ($projects): ?>
                        <div class="projects__search" id="project-search" hidden>
                            <label class="projects__search-label" for="project-filter">Tìm theo tên, nhóm hoặc loại</label>
                            <input class="projects__input" type="search" id="project-filter" placeholder="Ví dụ: Laravel" autocomplete="off">
                        </div>
                    <?php endif; ?>
                </div>

                <?php if ($projects): ?>
                    <ul class="projects__grid" id="project-list">
                        <?php foreach ($projects as $project): ?>
                            <li class="project">
                                <a class="project__link" href="<?= escapeLocalhost($project['url']) ?>">
                                    <span class="project__name"><?= escapeLocalhost($project['name']) ?></span>
                                    <span class="project__type"><?= escapeLocalhost($project['type']) ?></span>
                                    <span class="project__path"><?= escapeLocalhost($project['group'] ?: 'Thư mục gốc') ?></span>
                                    <span class="project__arrow" aria-hidden="true">↗</span>
                                </a>
                            </li>
                        <?php endforeach; ?>
                    </ul>
                    <p class="projects__empty" id="project-empty" hidden>Không tìm thấy dự án phù hợp.</p>
                    <button class="projects__more" id="project-more" type="button" aria-controls="project-list" hidden>Xem thêm dự án</button>
                <?php else: ?>
                    <p class="projects__empty">Chưa có dự án web trong thư mục này. Khi có tệp index ở gốc dự án hoặc trong thư mục <code class="projects__code">public</code> của dự án PHP, đường dẫn sẽ xuất hiện ở đây.</p>
                <?php endif; ?>
            </section>

            <details class="diagnostics">
                <summary class="diagnostics__summary">Xem tiện ích mở rộng PHP</summary>
                <ul class="diagnostics__extensions">
                    <?php foreach ($extensions as $extension): ?>
                        <?php $loaded = extension_loaded($extension); ?>
                        <li class="diagnostics__extension<?= $loaded ? '' : ' diagnostics__extension--off' ?>">
                            <?= escapeLocalhost($extension) ?> · <?= $loaded ? 'Đã bật' : 'Chưa bật' ?>
                        </li>
                    <?php endforeach; ?>
                </ul>
            </details>
        </main>

        <footer class="localhost__footer">
            <span class="localhost__footer-label">Thư mục web đang phục vụ</span>
            <code class="localhost__footer-path"><?= escapeLocalhost($root) ?></code>
        </footer>
    </div>
    <?php if ($projects): ?>
        <script class="projects__script">
            const search = document.querySelector('#project-search');
            const input = document.querySelector('#project-filter');
            const count = document.querySelector('#project-count');
            const empty = document.querySelector('#project-empty');
            const more = document.querySelector('#project-more');
            const rows = [...document.querySelectorAll('.project')];
            const normalize = value => value.toLowerCase().normalize('NFD').replace(/\p{Diacritic}/gu, '').replace(/đ/g, 'd');
            const pageSize = 12;
            let visibleLimit = pageSize;

            function renderProjects() {
                const term = normalize(input.value.trim());
                let matches = 0;
                rows.forEach(row => {
                    const match = normalize(row.textContent.replace(/\s+/g, ' ')).includes(term);
                    if (match) matches += 1;
                    row.hidden = !match || matches > visibleLimit;
                });
                count.textContent = matches + ' dự án';
                empty.hidden = matches > 0;
                more.hidden = matches <= visibleLimit;
            }

            search.hidden = false;
            renderProjects();
            input.addEventListener('input', () => {
                visibleLimit = pageSize;
                renderProjects();
            });
            more.addEventListener('click', () => {
                const previousCards = new Set(rows.filter(row => !row.hidden));
                visibleLimit += pageSize;
                renderProjects();
                rows.find(row => !row.hidden && !previousCards.has(row))?.querySelector('.project__link')?.focus();
            });
        </script>
    <?php endif; ?>
</body>
</html>
