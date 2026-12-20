import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:claude_remote_control/app.dart';
import 'package:claude_remote_control/controllers/app_controller.dart';
import 'package:claude_remote_control/models/models.dart';
import 'package:claude_remote_control/screens/permission_screen.dart';
import 'package:claude_remote_control/services/deep_links.dart';
import 'package:claude_remote_control/services/platform_files.dart';
import 'package:claude_remote_control/services/platform_links.dart';

import 'fakes.dart';

class FakeDeepLinkService implements DeepLinkService {
  final _controller = StreamController<Uri>.broadcast();
  Uri? initialLink;

  void emit(Uri uri) => _controller.add(uri);

  @override
  Future<Uri?> getInitialLink() async => initialLink;

  @override
  Stream<Uri> get links => _controller.stream;

  @override
  Future<void> dispose() async {
    if (!_controller.isClosed) await _controller.close();
  }
}

class FakePlatformFiles implements PlatformFiles {
  List<PickedFile> photos = [];
  List<PickedFile> files = [];
  final List<({String name, String mime, Uint8List bytes})> saved = [];

  @override
  Future<List<PickedFile>> pick({required bool imagesOnly}) async =>
      imagesOnly ? photos : files;

  @override
  Future<bool> saveBytes({
    required String name,
    required String mime,
    required Uint8List bytes,
  }) async {
    saved.add((name: name, mime: mime, bytes: bytes));
    return true;
  }
}

class FakePlatformLinks implements PlatformLinks {
  final List<String> opened = [];
  bool result = true;

  @override
  Future<bool> openUrl(String url) async {
    opened.add(url);
    return result;
  }
}

class TestEnv {
  TestEnv({
    required this.backend,
    required this.realtime,
    required this.credentials,
    required this.preferences,
    required this.controller,
  });

  final FakeBackend backend;
  final FakeRealtimeClient realtime;
  final MemoryCredentialStore credentials;
  final MemoryPreferencesStore preferences;
  final AppController controller;
}

Future<TestEnv> createReadyEnv({
  FakeBackend? backend,
  FakeRealtimeClient? realtime,
}) async {
  final FakeBackend resolvedBackend;
  if (backend != null) {
    resolvedBackend = backend;
  } else {
    resolvedBackend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Fix parser',
          project: 'demo-project',
          lastPrompt: 'Run the parser tests',
          lastAssistant: '**All tests pass.**\n\n- parser ok',
        ),
      ];
  }
  final resolvedRealtime = realtime ?? FakeRealtimeClient();
  final credentials = MemoryCredentialStore();
  final preferences = MemoryPreferencesStore();
  final controller = AppController(
    credentials: credentials,
    preferences: preferences,
    realtimeFactory: () => resolvedRealtime,
    httpClientFactory: resolvedBackend.client,
    reconnectDelays: const [Duration(milliseconds: 10)],
    heartbeatInterval: const Duration(hours: 1),
    staleConnectionTimeout: const Duration(hours: 1),
  );
  await controller.init();
  await controller.pair(
    baseUrl: resolvedBackend.baseUrl,
    code: resolvedBackend.pairCode,
    deviceName: 'Pixel test',
  );
  for (var i = 0; i < 8; i++) {
    await Future<void>.value();
  }
  return TestEnv(
    backend: resolvedBackend,
    realtime: resolvedRealtime,
    credentials: credentials,
    preferences: preferences,
    controller: controller,
  );
}


Future<void> flush(WidgetTester tester, [int totalMs = 500]) async {
  const step = 25;
  for (var elapsed = 0; elapsed < totalMs; elapsed += step) {
    await tester.pump(const Duration(milliseconds: step));
  }
}

Future<void> pumpApp(
  WidgetTester tester,
  AppController controller, {
  DeepLinkService? deepLinks,
}) async {
  tester.view.physicalSize = const Size(430, 932);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(() {
    tester.view.resetPhysicalSize();
    tester.view.resetDevicePixelRatio();
  });
  await tester.pumpWidget(CrcApp(
    controller: controller,
    deepLinks: deepLinks ?? FakeDeepLinkService(),
  ));
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 50));
}


Future<void> scrollTo(WidgetTester tester, Finder target, Key listKey) async {
  await tester.dragUntilVisible(
    target,
    find.byKey(listKey),
    const Offset(0, -250),
  );
  await tester.pump();
}

Future<void> closeApp(WidgetTester tester, AppController controller) async {
  await tester.pumpWidget(const SizedBox());
  controller.dispose();
  await tester.pump();
}

void main() {
  testWidgets('pairing screen validates input and pairs a phone', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(id: 'session-1', title: 'Fix parser', project: 'demo-project'),
      ];
    final realtime = FakeRealtimeClient();
    final credentials = MemoryCredentialStore();
    final preferences = MemoryPreferencesStore();
    final controller = AppController(
      credentials: credentials,
      preferences: preferences,
      realtimeFactory: () => realtime,
      httpClientFactory: backend.client,
      heartbeatInterval: const Duration(hours: 1),
      staleConnectionTimeout: const Duration(hours: 1),
    );
    await controller.init();
    await pumpApp(tester, controller);
    expect(find.byKey(const Key('pairing-url')), findsOneWidget);
    expect(find.text('Pair device'), findsOneWidget);

    await tester.tap(find.byKey(const Key('pairing-submit')));
    await tester.pump();
    expect(find.textContaining('Workstation URL is required'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('pairing-url')), backend.baseUrl);
    await tester.enterText(find.byKey(const Key('pairing-code')), 'WRONG-CODE');
    await tester.tap(find.byKey(const Key('pairing-submit')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 30));
    expect(find.textContaining('pairing code is invalid'), findsOneWidget);
    expect(controller.phase, AppPhase.needsPairing);

    await tester.enterText(find.byKey(const Key('pairing-code')), 'abcd-efgh');
    await tester.enterText(find.byKey(const Key('pairing-device')), 'Pixel 9');
    await tester.tap(find.byKey(const Key('pairing-submit')));
    await flush(tester);

    expect(find.text('Claude Remote Control'), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(credentials.tokens[backend.baseUrl], 'paired-token');
    expect(backend.pairCalls, 2);
    await closeApp(tester, controller);
  });

  testWidgets('dashboard filters, opens session, sends prompt and keeps draft', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Running task',
          project: 'alpha-project',
          state: SessionState.running,
          lastPrompt: 'Run the parser tests',
          lastAssistant: '**All tests pass.**\n\n- parser ok',
        ),
        makeSession(
          id: 'session-2',
          title: 'Finished task',
          project: 'beta-project',
          state: SessionState.completed,
          lastPrompt: 'Done prompt',
          lastAssistant: 'All done',
          lastActivity: DateTime.now().subtract(const Duration(minutes: 3)),
        ),
      ]
      ..conversations['session-2'] = [
        ConversationItem(
          kind: 'user_message',
          id: 'user:u1',
          tsMs: DateTime.now().millisecondsSinceEpoch - 90000,
          blocks: const [ConversationBlock(type: 'text', text: 'Done prompt')],
        ),
        ConversationItem(
          kind: 'assistant_message',
          id: 'assistant:m1',
          tsMs: DateTime.now().millisecondsSinceEpoch - 80000,
          messageId: 'm1',
          blocks: const [ConversationBlock(type: 'text', text: '**All done**')],
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.text('alpha-project'), findsOneWidget);
    expect(find.text('beta-project'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('filter-completed')));
    await tester.pump();
    await tester.tap(find.byKey(const Key('filter-completed')));
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);

    await tester.tap(find.byKey(const Key('session-card-session-2')));
    await flush(tester);
    expect(find.byKey(const Key('conversation-list')), findsOneWidget);
    expect(find.textContaining('All done'), findsWidgets);
    expect(find.text('Activity'), findsNothing);
    expect(find.text('Latest exchange'), findsNothing);
    expect(find.text('Prompt delivery'), findsNothing);

    await tester.enterText(find.byKey(const Key('session-composer')), 'Follow up prompt');
    await tester.pump();
    expect(env.controller.draftFor('session-2'), 'Follow up prompt');
    await tester.tap(find.byKey(const Key('session-send')));
    await flush(tester);

    expect(backend.promptBodies.last['prompt'], 'Follow up prompt');
    expect(env.controller.draftFor('session-2'), isEmpty);
    expect(env.controller.promptsFor('session-2').first.prompt, 'Follow up prompt');
    expect(find.text('QUEUED'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('dashboard groups sessions by folder and collapses groups', (tester) async {
    final now = DateTime.now();
    final backend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Newest alpha',
          project: 'alpha-project',
          lastActivity: now,
        ),
        makeSession(
          id: 'session-2',
          title: 'Worktree alpha',
          project: 'alpha-project',
          cwd: 'C:\\work\\alpha-worktree',
          lastActivity: now.subtract(const Duration(minutes: 1)),
        ),
        makeSession(
          id: 'session-3',
          title: 'Beta task',
          project: 'beta-project',
          lastActivity: now.subtract(const Duration(minutes: 2)),
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    final alphaHeader = find.byKey(const Key('folder-group-alpha-project'));
    final betaHeader = find.byKey(const Key('folder-group-beta-project'));
    expect(alphaHeader, findsOneWidget);
    expect(betaHeader, findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const Key('folder-count-alpha-project')),
        matching: find.text('2'),
      ),
      findsOneWidget,
    );
    expect(
      tester.getTopLeft(alphaHeader).dy,
      lessThan(tester.getTopLeft(betaHeader).dy),
    );
    expect(
      tester.getTopLeft(find.byKey(const Key('session-card-session-1'))).dy,
      lessThan(tester.getTopLeft(find.byKey(const Key('session-card-session-2'))).dy),
    );

    await tester.tap(find.byKey(const Key('collapse-all-folders-btn')));
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);
    expect(find.byKey(const Key('session-card-session-2')), findsNothing);
    expect(find.byKey(const Key('session-card-session-3')), findsNothing);
    expect(find.text('Expand all'), findsOneWidget);
    await tester.tap(find.byKey(const Key('collapse-all-folders-btn')));
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-3')), findsOneWidget);
    expect(find.text('Collapse all'), findsOneWidget);

    await tester.tap(alphaHeader);
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);
    expect(find.byKey(const Key('session-card-session-2')), findsNothing);
    expect(find.byKey(const Key('session-card-session-3')), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const Key('folder-count-alpha-project')),
        matching: find.text('2'),
      ),
      findsOneWidget,
    );

    await tester.tap(alphaHeader);
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);

    await tester.enterText(find.byKey(const Key('session-search')), 'BETA');
    await tester.pump();
    expect(alphaHeader, findsNothing);
    expect(betaHeader, findsOneWidget);
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);
    expect(find.byKey(const Key('session-card-session-3')), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('dashboard search filters sessions by name, project, path, and id', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(
          id: 'session-1',
          title: 'Fix parser',
          project: 'alpha-project',
          state: SessionState.running,
        ),
        makeSession(
          id: 'session-2',
          title: 'Deploy docs',
          project: 'beta-project',
          state: SessionState.completed,
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);

    await tester.enterText(find.byKey(const Key('session-search')), 'ALPHA');
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsNothing);

    await tester.enterText(find.byKey(const Key('session-search')), 'deploy');
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsNothing);
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);

    await tester.enterText(find.byKey(const Key('session-search')), 'session-1');
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsNothing);

    await tester.enterText(find.byKey(const Key('session-search')), 'no-match');
    await tester.pump();
    expect(find.text('No sessions match your search'), findsOneWidget);

    await tester.tap(find.byKey(const Key('session-search-clear')));
    await tester.pump();
    expect(find.byKey(const Key('session-card-session-1')), findsOneWidget);
    expect(find.byKey(const Key('session-card-session-2')), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('dashboard and session screen use Desktop session name as primary label', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(id: 'session-1', title: 'Desktop session name', project: 'demo-project'),
        makeSession(id: 'session-2', title: '', project: 'fallback-project', state: SessionState.idle),
        makeSession(id: 'session-3', title: 'same-name', project: 'same-name', state: SessionState.idle),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.text('Desktop session name'), findsOneWidget);
    expect(find.text('demo-project'), findsOneWidget);
    expect(find.text('fallback-project'), findsNWidgets(2));
    expect(find.text('same-name'), findsNWidgets(2));

    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    expect(find.text('Desktop session name'), findsWidgets);
    expect(find.text('demo-project'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('SessionTitleUpdated event refreshes the session name from backend', (tester) async {
    final backend = FakeBackend()
      ..sessions = [
        makeSession(id: 'session-1', title: 'Old prompt preview', project: 'demo-project'),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    expect(find.text('Old prompt preview'), findsOneWidget);

    backend.sessions = [
      makeSession(id: 'session-1', title: 'Renamed in Desktop', project: 'demo-project'),
    ];
    env.realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 3000,
        sessionId: 'session-1',
        kind: 'SessionTitleUpdated',
        summary: 'Session name updated',
        detail: null,
      ),
    );
    await flush(tester, 300);
    expect(find.text('Renamed in Desktop'), findsOneWidget);
    expect(find.text('Old prompt preview'), findsNothing);
    await closeApp(tester, env.controller);
  });

  testWidgets('approvals and permission screens prefer live Desktop session name', (tester) async {
    final interaction = makeInteraction(
      id: 'int-1',
      sessionId: 'session-1',
      project: 'demo-project',
      sessionTitle: 'Stale snapshot',
      summary: 'Bash: cargo test',
    );
    final backend = FakeBackend()
      ..sessions = [
        makeSession(id: 'session-1', title: 'Desktop renamed name', project: 'demo-project'),
      ]
      ..interactions = [interaction];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    await tester.tap(find.text('Approvals'));
    await flush(tester);
    expect(find.text('Desktop renamed name'), findsOneWidget);
    expect(find.text('demo-project'), findsOneWidget);
    expect(find.textContaining('Stale snapshot'), findsNothing);

    await tester.tap(find.byKey(const Key('review-int-1')));
    await flush(tester);
    expect(find.text('Desktop renamed name'), findsWidgets);
    expect(find.text('demo-project'), findsOneWidget);
    expect(find.textContaining('Stale snapshot'), findsNothing);
    await closeApp(tester, env.controller);
  });

  testWidgets('permission screen rejects with explanation and confirms high-risk approvals', (tester) async {
    final normal = makeInteraction(
      id: 'int-normal',
      summary: 'Bash: cargo test',
      toolInput: {'command': 'cargo test', 'description': 'Run tests'},
    );
    final risky = makeInteraction(
      id: 'int-risk',
      summary: 'Bash: rm -rf build',
      toolInput: {'command': 'rm -rf build', 'description': 'Clean build'},
    );
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [normal, risky];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);

    expect(find.byKey(const Key('dashboard-pending-card')), findsOneWidget);
    await tester.tap(find.text('Approvals'));
    await flush(tester);
    expect(find.byKey(const Key('approval-card-int-normal')), findsOneWidget);
    expect(find.byKey(const Key('approval-card-int-risk')), findsOneWidget);

    await tester.tap(find.byKey(const Key('review-int-normal')));
    await flush(tester);
    expect(find.text('Requested operation'), findsOneWidget);
    expect(find.text('cargo test'), findsWidgets);
    await tester.enterText(
      find.byKey(const Key('permission-reject-message')),
      'Not needed right now',
    );
    await tester.tap(find.byKey(const Key('permission-reject-btn')));
    await flush(tester);

    expect(backend.respondBodies.last['action'], 'reject');
    expect(backend.respondBodies.last['message'], 'Not needed right now');
    expect(backend.respondBodies.last['session_id'], 'session-1');
    expect(find.byKey(const Key('approval-card-int-normal')), findsNothing);

    // High-risk approval requires explicit confirmation.
    await tester.tap(find.byKey(const Key('review-int-risk')));
    await flush(tester);
    expect(find.text('HIGH-RISK COMMAND'), findsOneWidget);
    final callsBefore = backend.respondBodies.length;
    await tester.tap(find.byKey(const Key('permission-approve-btn')));
    await flush(tester);
    expect(find.text('Confirm high-risk action'), findsOneWidget);
    expect(backend.respondBodies.length, callsBefore);
    await tester.tap(find.byKey(const Key('high-risk-confirm')));
    await flush(tester);

    expect(backend.respondBodies.length, callsBefore + 1);
    expect(backend.respondBodies.last['action'], 'approve');
    expect(backend.respondBodies.last.containsKey('message'), isFalse);
    expect(env.controller.pendingInteractions, isEmpty);
    await closeApp(tester, env.controller);
  });

  testWidgets('permission screen disables actions while busy', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()]
      ..respondDelay = const Duration(milliseconds: 150);
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.text('Approvals'));
    await flush(tester);
    await tester.tap(find.byKey(const Key('review-interaction-1')));
    await flush(tester);

    await tester.tap(find.byKey(const Key('permission-approve-btn')));
    await tester.pump(const Duration(milliseconds: 20));
    final approveButton = tester.widget<FilledButton>(
      find.byKey(const Key('permission-approve-btn')),
    );
    expect(approveButton.onPressed, isNull);
    await flush(tester, 600);
    expect(backend.respondBodies, hasLength(1));
    expect(backend.respondBodies.single['action'], 'approve');
    await closeApp(tester, env.controller);
  });

  testWidgets('question form renders single, multi and free-text questions', (tester) async {
    final interaction = makeInteraction(
      id: 'question-1',
      kind: 'question',
      toolName: 'AskUserQuestion',
      summary: 'Ask user',
      toolInput: {
        'questions': [
          {
            'question': 'Which framework?',
            'header': 'Framework',
            'options': [
              {'label': 'React', 'description': 'Component library'},
              {'label': 'Vue', 'description': 'Progressive framework'},
            ],
            'multiSelect': false,
          },
          {
            'question': 'Pick features',
            'header': 'Features',
            'options': [
              {'label': 'Dark mode', 'description': ''},
              {'label': 'Offline', 'description': ''},
            ],
            'multiSelect': true,
          },
          {
            'question': 'Anything else?',
            'header': 'Notes',
            'options': [],
            'multiSelect': false,
          },
        ],
      },
    );
    tester.view.physicalSize = const Size(500, 1800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });
    Map<String, String>? submitted;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: QuestionForm(
              interaction: interaction,
              onSubmit: (answers) async {
                submitted = answers;
              },
            ),
          ),
        ),
      ),
    );
    expect(find.text('Which framework?'), findsOneWidget);
    expect(find.text('Pick features'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await tester.pump();
    expect(find.textContaining('answer every question'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('question-0-option-1')));
    await tester.tap(find.byKey(const Key('question-0-option-1')));
    await tester.ensureVisible(find.byKey(const Key('question-1-option-0')));
    await tester.tap(find.byKey(const Key('question-1-option-0')));
    await tester.ensureVisible(find.byKey(const Key('question-1-option-1')));
    await tester.tap(find.byKey(const Key('question-1-option-1')));
    await tester.ensureVisible(find.byKey(const Key('question-2-custom')));
    await tester.enterText(find.byKey(const Key('question-2-custom')), 'Ship it');
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await flush(tester);

    expect(submitted, {
      'Which framework?': 'Vue',
      'Pick features': 'Dark mode, Offline',
      'Anything else?': 'Ship it',
    });

    // Custom answer overrides a selected option.
    await tester.ensureVisible(find.byKey(const Key('question-0-option-0')));
    await tester.tap(find.byKey(const Key('question-0-option-0')));
    await tester.ensureVisible(find.byKey(const Key('question-0-custom')));
    await tester.enterText(find.byKey(const Key('question-0-custom')), 'Svelte');
    await tester.pump();
    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await flush(tester);
    expect(submitted!['Which framework?'], 'Svelte');
  });

  testWidgets('session retries failed prompts and confirms uncertain resend', (tester) async {
    final now = DateTime.now();
    final session = makeSession(id: 'session-1', title: 'Retry task');
    final failed = PromptRecord(
      id: 'prompt-failed',
      sessionId: 'session-1',
      clientRequestId: 'req-1',
      prompt: 'failed prompt text',
      status: PromptStatus.failed,
      createdAt: now,
      updatedAt: now,
      submittedAt: null,
      confirmedAt: null,
      claudePromptId: null,
      error: 'adapter failed',
      detail: null,
    );
    final uncertain = PromptRecord(
      id: 'prompt-uncertain',
      sessionId: 'session-1',
      clientRequestId: 'req-2',
      prompt: 'uncertain prompt text',
      status: PromptStatus.deliveryUncertain,
      createdAt: now.subtract(const Duration(seconds: 5)),
      updatedAt: now,
      submittedAt: null,
      confirmedAt: null,
      claudePromptId: null,
      error: null,
      detail: 'no confirmation',
    );
    final backend = FakeBackend()
      ..sessions = [session]
      ..prompts['session-1'] = [failed, uncertain]
      ..nextPromptStatus = PromptStatus.submitted;
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(find.text('FAILED'), findsOneWidget);
    expect(find.text('DELIVERY UNCERTAIN'), findsOneWidget);
    expect(find.textContaining('Delivery is uncertain'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('prompt-retry-prompt-failed')));
    await tester.tap(find.byKey(const Key('prompt-retry-prompt-failed')));
    await flush(tester);
    expect(find.text('Retry failed prompt?'), findsOneWidget);
    await tester.tap(find.byKey(const Key('retry-confirm')));
    await flush(tester);
    expect(backend.promptBodies, hasLength(1));
    expect(backend.promptBodies.single['prompt'], 'failed prompt text');

    await tester.ensureVisible(find.byKey(const Key('prompt-retry-prompt-uncertain')));
    await tester.tap(find.byKey(const Key('prompt-retry-prompt-uncertain')));
    await flush(tester);
    expect(find.text('Resend uncertain prompt?'), findsOneWidget);
    expect(find.textContaining('could duplicate'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await flush(tester);
    expect(backend.promptBodies, hasLength(1));
    await closeApp(tester, env.controller);
  });

  testWidgets('settings toggles theme, notifications and revokes devices', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..devices = [
        PublicDevice(
          id: 'device-1',
          name: 'Pixel test',
          createdAt: DateTime.fromMillisecondsSinceEpoch(1000),
          lastSeenAt: DateTime.now(),
        ),
        PublicDevice(
          id: 'device-2',
          name: 'Tablet',
          createdAt: DateTime.fromMillisecondsSinceEpoch(2000),
          lastSeenAt: DateTime.now(),
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.text('Settings'));
    await flush(tester);

    expect(find.text('Connection diagnostics'), findsOneWidget);

    await scrollTo(tester, find.byKey(const Key('device-revoke-device-2')), const Key('settings-list'));
    expect(find.text('Tablet'), findsOneWidget);
    await tester.tap(find.byKey(const Key('device-revoke-device-2')));
    await flush(tester);
    expect(find.text('Revoke device?'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Revoke'));
    await flush(tester);
    expect(
      backend.requests.any((request) =>
          request.method == 'DELETE' && request.url.contains('/devices/device-2')),
      isTrue,
    );
    expect(find.text('Tablet'), findsNothing);

    await scrollTo(tester, find.text('Dark'), const Key('settings-list'));
    await tester.tap(find.text('Dark'));
    await tester.pump();
    expect(env.controller.themeMode, ThemeMode.dark);
    expect(tester.widget<MaterialApp>(find.byType(MaterialApp)).themeMode, ThemeMode.dark);

    await scrollTo(tester, find.byKey(const Key('settings-group-activity')), const Key('settings-list'));
    expect(
      tester.widget<SwitchListTile>(find.byKey(const Key('settings-group-activity'))).value,
      isTrue,
    );
    await tester.tap(find.byKey(const Key('settings-group-activity')));
    await tester.pump();
    expect(env.controller.groupConversationActivity, isFalse);
    await tester.tap(find.byKey(const Key('settings-group-activity')));
    await tester.pump();
    expect(env.controller.groupConversationActivity, isTrue);

    final messenger = tester.state<ScaffoldMessengerState>(find.byType(ScaffoldMessenger));
    messenger.clearSnackBars();
    await tester.pump();
    await scrollTo(tester, find.byKey(const Key('notify-send-test')), const Key('settings-list'));
    expect(find.byKey(const Key('notify-provider-status')), findsOneWidget);
    await tester.tap(find.byKey(const Key('notify-send-test')));
    await flush(tester, 500);
    expect(backend.testNotificationCalls, 1);
    expect(find.text('Test notification sent'), findsOneWidget);

    await scrollTo(tester, find.byKey(const Key('notify-privacy-safe')), const Key('settings-list'));
    await tester.tap(find.byKey(const Key('notify-privacy-safe')));
    await tester.pump();
    expect(env.controller.notificationPreferences.privacySafeContent, isFalse);
    await closeApp(tester, env.controller);
  });

  testWidgets('connection loss banner shows while approvals and drafts remain', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession()]
      ..interactions = [makeInteraction()];
    final realtime = FakeRealtimeClient(autoConnect: false);
    final env = await createReadyEnv(backend: backend, realtime: realtime);
    await pumpApp(tester, env.controller);
    realtime.emitConnected();
    await tester.pump(const Duration(milliseconds: 20));
    env.controller.updateDraft('session-1', 'keep this draft');
    await tester.pump();
    realtime.emitDisconnected();
    await tester.pump(const Duration(milliseconds: 2));

    expect(env.controller.connectionPhase, ConnectionPhase.reconnecting);
    expect(find.textContaining('Connection lost'), findsOneWidget);
    expect(find.textContaining('Pending'), findsOneWidget);
    expect(env.controller.pendingInteractions, hasLength(1));
    expect(env.controller.draftFor('session-1'), 'keep this draft');
    await closeApp(tester, env.controller);
  });
  testWidgets('session notification sheet toggles per-session preferences', (tester) async {
    final backend = FakeBackend()..sessions = [makeSession(id: 'session-1', title: 'Mute me')];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('session-notifications-btn')));
    await flush(tester);
    expect(find.text('Notifications for this session'), findsOneWidget);
    expect(
      tester.widget<Text>(find.byKey(const Key('session-notification-sheet-name'))).data,
      'Mute me',
    );

    backend.sessions = [makeSession(id: 'session-1', title: 'Renamed while open')];
    env.realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 1000,
        sessionId: 'session-1',
        kind: 'SessionTitleUpdated',
        summary: 'Session name updated',
        detail: null,
      ),
    );
    await flush(tester, 250);
    expect(
      tester.widget<Text>(find.byKey(const Key('session-notification-sheet-name'))).data,
      'Renamed while open',
    );

    await tester.tap(find.byKey(const Key('session-mute-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['muted'], isTrue);
    expect(env.controller.sessionNotificationPrefsFor('session-1').muted, isTrue);

    await tester.tap(find.byKey(const Key('session-mute-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['muted'], isFalse);
    await tester.tap(find.byKey(const Key('session-reminders-switch')));
    await flush(tester);
    expect(backend.sessionNotificationPrefs['session-1']?['reminders_enabled'], isFalse);
    await closeApp(tester, env.controller);
  });

  testWidgets('deep link opens session and pending permission screen', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1', title: 'Deep linked task')]
      ..interactions = [makeInteraction(id: 'interaction-1', sessionId: 'session-1')]
      ..conversations['session-1'] = [
        ConversationItem(
          kind: 'assistant_message',
          id: 'assistant:m1',
          tsMs: DateTime.now().millisecondsSinceEpoch,
          messageId: 'm1',
          blocks: const [ConversationBlock(type: 'text', text: 'Deep linked reply')],
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    final links = FakeDeepLinkService();
    await pumpApp(tester, env.controller, deepLinks: links);
    links.emit(
      Uri.parse('claude-remote-control://session/session-1?interaction=interaction-1'),
    );
    await tester.pump();
    await flush(tester, 700);
    await flush(tester, 300);
    expect(find.text('Permission request'), findsOneWidget);
    expect(find.text('cargo test'), findsWidgets);
    tester.state<NavigatorState>(find.byType(Navigator).first).pop();
    await flush(tester);
    expect(find.textContaining('Deep linked reply'), findsWidgets);
    await closeApp(tester, env.controller);
  });

  testWidgets('conversation renders bubbles, tool cards and info sheet without Activity', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1', title: 'Chat task')]
      ..conversations['session-1'] = [
        makeUserMessage('user:u1', 'Hello Claude'),
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(type: 'text', text: 'Let me check.'),
            ConversationBlock(
              type: 'tool_use',
              id: 'call_1',
              name: 'Bash',
              input: {'command': 'echo ok'},
            ),
          ],
          messageId: 'm1',
        ),
        makeToolResult('tool_result:tr1', 'call_1', 'ok'),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(find.textContaining('Hello Claude'), findsOneWidget);
    expect(find.textContaining('Let me check.'), findsOneWidget);
    expect(find.byKey(const Key('activity-group-call_1')), findsOneWidget);
    expect(find.text('1 tool step'), findsOneWidget);
    expect(find.text('Done'), findsOneWidget);
    expect(find.text('Bash'), findsNothing);
    expect(find.byKey(const Key('activity-tool-call_1')), findsNothing);
    expect(find.byKey(const Key('tool-card-call_1')), findsNothing);
    expect(find.text('Tool result'), findsNothing);
    expect(find.text('Activity'), findsNothing);
    expect(find.text('Latest exchange'), findsNothing);
    expect(find.text('Prompt delivery'), findsNothing);

    await tester.tap(find.text('1 tool step'));
    await flush(tester);
    expect(find.byKey(const Key('activity-tool-call_1')), findsOneWidget);
    expect(find.text('Input'), findsOneWidget);
    expect(find.text('Result'), findsOneWidget);
    expect(find.textContaining('echo ok'), findsWidgets);
    expect(find.text('ok'), findsOneWidget);

    await tester.tap(find.byKey(const Key('session-info-btn')));
    await flush(tester);
    expect(find.text('Session info'), findsOneWidget);
    expect(find.text('session-1'), findsOneWidget);
    expect(find.text('C:\\work\\demo-project'), findsOneWidget);
    expect(find.textContaining('Last activity'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('activity bundling groups thinking and tools and respects setting', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversations['session-1'] = [
        makeUserMessage('user:u1', 'Question'),
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(type: 'thinking', text: 'Secret reasoning'),
            ConversationBlock(
              type: 'tool_use',
              id: 'call_1',
              name: 'Bash',
              input: {'command': 'echo hi'},
            ),
            ConversationBlock(type: 'text', text: 'Visible answer'),
          ],
          messageId: 'm1',
        ),
        makeToolResult('tool_result:tr1', 'call_1', 'hi'),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(env.controller.groupConversationActivity, isTrue);
    expect(find.text('1 thinking · 1 tool step'), findsOneWidget);
    expect(find.textContaining('Visible answer'), findsOneWidget);
    expect(find.text('Secret reasoning'), findsNothing);
    expect(find.byKey(const Key('activity-tool-call_1')), findsNothing);

    await tester.tap(find.text('1 thinking · 1 tool step'));
    await flush(tester);
    expect(find.text('Secret reasoning'), findsOneWidget);
    expect(find.byKey(const Key('activity-tool-call_1')), findsOneWidget);
    expect(find.text('Input'), findsOneWidget);
    expect(find.text('Result'), findsOneWidget);
    expect(find.text('hi'), findsOneWidget);

    await env.controller.setGroupConversationActivity(false);
    await flush(tester);
    expect(find.text('1 thinking · 1 tool step'), findsNothing);
    expect(find.byKey(const Key('thinking-card-assistant:m1:block:0')), findsOneWidget);
    expect(find.byKey(const Key('tool-card-call_1')), findsOneWidget);

    await tester.tap(find.byKey(const Key('thinking-card-assistant:m1:block:0')));
    await flush(tester);
    expect(find.byKey(const Key('thinking-content-assistant:m1:block:0')), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('prompt bubbles merge with transcript and poll for replies', (tester) async {
    final now = DateTime.now();
    final prompt = PromptRecord(
      id: 'prompt-1',
      sessionId: 'session-1',
      clientRequestId: 'req-1',
      prompt: 'Run tests',
      status: PromptStatus.queued,
      createdAt: now,
      updatedAt: now,
      submittedAt: null,
      confirmedAt: null,
      claudePromptId: null,
      error: null,
      detail: null,
    );
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..prompts['session-1'] = [prompt];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    expect(find.textContaining('Run tests'), findsOneWidget);
    expect(find.text('QUEUED'), findsOneWidget);

    backend.prompts['session-1'] = [
      PromptRecord(
        id: 'prompt-1',
        sessionId: 'session-1',
        clientRequestId: 'req-1',
        prompt: 'Run tests',
        status: PromptStatus.confirmed,
        createdAt: now,
        updatedAt: now.add(const Duration(seconds: 1)),
        submittedAt: now.add(const Duration(seconds: 1)),
        confirmedAt: now.add(const Duration(seconds: 1)),
        claudePromptId: 'claude-1',
        error: null,
        detail: null,
      ),
    ];
    backend.conversations['session-1'] = [
      makeUserMessage('user:u1', 'Run tests', tsMs: now.millisecondsSinceEpoch + 1000),
      makeAssistantMessage(
        'assistant:m1',
        const [ConversationBlock(type: 'text', text: 'Tests are green.')],
        messageId: 'm1',
        tsMs: now.millisecondsSinceEpoch + 2000,
      ),
    ];
    env.realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: now.millisecondsSinceEpoch + 2000,
        sessionId: 'session-1',
        kind: 'PromptConfirmed',
        summary: 'confirmed',
        detail: null,
      ),
    );
    await flush(tester, 300);
    expect(find.textContaining('Run tests'), findsOneWidget);
    expect(find.textContaining('Tests are green.'), findsOneWidget);
    expect(find.text('QUEUED'), findsNothing);

    backend.conversations['session-1']!.add(
      makeAssistantMessage(
        'assistant:m2',
        const [ConversationBlock(type: 'text', text: 'Polled reply')],
        messageId: 'm2',
        tsMs: now.millisecondsSinceEpoch + 3000,
      ),
    );
    await flush(tester, 1700);
    expect(find.textContaining('Polled reply'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('pending question renders inline form and submits answers', (tester) async {
    final toolInput = {
      'questions': [
        {
          'question': 'Mock phone question?',
          'header': 'Mock',
          'options': [
            {'label': 'Alpha', 'description': 'First option'},
            {'label': 'Beta', 'description': 'Second option'},
          ],
          'multiSelect': false,
        },
      ],
    };
    final interaction = makeInteraction(
      id: 'question-inline',
      kind: 'question',
      toolName: 'AskUserQuestion',
      summary: 'AskUserQuestion: Mock phone question?',
      toolInput: toolInput,
    );
    final backend = FakeBackend()
      ..allowQuestionAnswers = true
      ..sessions = [makeSession(id: 'session-1')]
      ..interactions = [interaction]
      ..conversations['session-1'] = [
        makeAssistantMessage(
          'assistant:m1',
          [
            ConversationBlock(
              type: 'tool_use',
              id: 'call_q1',
              name: 'AskUserQuestion',
              input: toolInput,
            ),
          ],
          messageId: 'm1',
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(find.text('Question from Claude'), findsOneWidget);
    expect(find.text('Mock phone question?'), findsOneWidget);
    expect(find.text('Alpha'), findsOneWidget);
    expect(find.text('WAITING FOR ANSWER'), findsOneWidget);
    expect(find.textContaining('"questions"'), findsNothing);
    expect(find.byKey(const Key('tool-card-call_q1')), findsNothing);

    await tester.ensureVisible(find.byKey(const Key('question-0-option-0')));
    await tester.tap(find.byKey(const Key('question-0-option-0')));
    await tester.ensureVisible(find.byKey(const Key('question-submit')));
    await tester.tap(find.byKey(const Key('question-submit')));
    await flush(tester);
    expect(backend.respondBodies.last['action'], 'answer');
    expect(backend.respondBodies.last['answers'], {'Mock phone question?': 'Alpha'});
    await closeApp(tester, env.controller);
  });

  testWidgets('plan tool use renders readable plan card and plan approval screen', (tester) async {
    final toolInput = {
      'plan': '# Mock plan\n\n- step one\n- step two',
      'planFilePath': r'C:\mock\plan.md',
    };
    final interaction = makeInteraction(
      id: 'plan-1',
      kind: 'plan',
      toolName: 'ExitPlanMode',
      summary: 'ExitPlanMode: # Mock plan',
      toolInput: toolInput,
    );
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..interactions = [interaction]
      ..conversations['session-1'] = [
        makeAssistantMessage(
          'assistant:m1',
          [
            ConversationBlock(
              type: 'tool_use',
              id: 'call_plan',
              name: 'ExitPlanMode',
              input: toolInput,
            ),
          ],
          messageId: 'm1',
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    expect(find.text('Plan from Claude'), findsOneWidget);
    expect(find.text('Mock plan'), findsOneWidget);
    expect(find.text('Review plan'), findsOneWidget);
    expect(find.byKey(const Key('plan-review-plan-1')), findsOneWidget);
    expect(find.byKey(const Key('plan-card-call_plan')), findsOneWidget);
    expect(find.textContaining('"planFilePath"'), findsNothing);

    await tester.ensureVisible(find.byKey(const Key('plan-review-plan-1')));
    await tester.tap(find.byKey(const Key('plan-review-plan-1')));
    await flush(tester);
    expect(find.text('Plan for approval'), findsOneWidget);
    expect(find.text('Approve plan'), findsOneWidget);
    expect(find.text('Revise plan'), findsOneWidget);
    expect(find.text('Reject plan'), findsOneWidget);
    expect(find.text('Plan file'), findsOneWidget);

    await tester.tap(find.byKey(const Key('permission-approve-btn')));
    await flush(tester);
    expect(backend.respondBodies.last['action'], 'approve');
    expect(backend.respondBodies.last['session_id'], 'session-1');
    await closeApp(tester, env.controller);
  });

  testWidgets('plan approval revises with required feedback', (tester) async {
    final interaction = makeInteraction(
      id: 'plan-revise',
      kind: 'plan',
      toolName: 'ExitPlanMode',
      summary: 'ExitPlanMode: # Mock plan',
      toolInput: {'plan': '# Mock plan'},
    );
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..interactions = [interaction];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.text('Approvals'));
    await flush(tester);
    await tester.tap(find.byKey(const Key('review-plan-revise')));
    await flush(tester);

    await tester.tap(find.byKey(const Key('plan-revise-btn')));
    await flush(tester);
    expect(find.text('Enter feedback to revise the plan.'), findsOneWidget);
    expect(backend.respondBodies, isEmpty);

    await tester.enterText(
      find.byKey(const Key('plan-feedback-message')),
      'Add verification steps',
    );
    await tester.tap(find.byKey(const Key('plan-revise-btn')));
    await flush(tester);
    expect(backend.respondBodies.last['action'], 'revise');
    expect(backend.respondBodies.last['message'], 'Add verification steps');
    expect(backend.respondBodies.last['session_id'], 'session-1');
    await closeApp(tester, env.controller);
  });

  testWidgets('markdown links and bare urls open externally and unsafe links are rejected', (tester) async {
    final links = FakePlatformLinks();
    final original = PlatformLinks.instance;
    PlatformLinks.instance = links;
    addTearDown(() => PlatformLinks.instance = original);
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversations['session-1'] = [
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(
              type: 'text',
              text: '[Open docs](https://example.com/docs)',
            ),
            ConversationBlock(
              type: 'text',
              text: 'https://example.org/bare',
            ),
            ConversationBlock(
              type: 'text',
              text: '[Bad](javascript:alert(1))',
            ),
          ],
          messageId: 'm1',
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    await tester.tap(find.textContaining('Open docs'));
    await flush(tester);
    expect(links.opened, ['https://example.com/docs']);

    await tester.tap(find.textContaining('https://example.org/bare'));
    await flush(tester);
    expect(links.opened, [
      'https://example.com/docs',
      'https://example.org/bare',
    ]);

    await tester.tap(find.textContaining('Bad'));
    await flush(tester);
    expect(links.opened, hasLength(2));
    expect(find.text('Unsupported link'), findsOneWidget);

    links.result = false;
    await tester.tap(find.textContaining('Open docs'));
    await flush(tester);
    expect(find.text('No app can open this link'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('session attaches photos and files, uploads, and sends with attachment ids', (tester) async {
    final dir = Directory.systemTemp.createTempSync('crc-widget-attach-');
    addTearDown(() {
      try {
        dir.deleteSync(recursive: true);
      } catch (_) {}
    });
    final png = base64Decode(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
    );
    final photoFile = File('${dir.path}/photo.png')..writeAsBytesSync(png);
    final docFile = File('${dir.path}/notes.txt')..writeAsStringSync('hello notes');
    final platform = FakePlatformFiles()
      ..photos = [
        PickedFile(
          path: photoFile.path,
          name: 'photo.png',
          mime: 'image/png',
          size: png.length,
        ),
      ]
      ..files = [
        PickedFile(
          path: docFile.path,
          name: 'notes.txt',
          mime: 'text/plain',
          size: 11,
        ),
      ];
    final original = PlatformFiles.instance;
    PlatformFiles.instance = platform;
    addTearDown(() => PlatformFiles.instance = original);

    final backend = FakeBackend()..sessions = [makeSession(id: 'session-1')];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    await tester.tap(find.byKey(const Key('session-attach')));
    await flush(tester);
    expect(find.byKey(const Key('attach-photos')), findsOneWidget);
    expect(find.byKey(const Key('attach-files')), findsOneWidget);
    await tester.tap(find.byKey(const Key('attach-photos')));
    await flush(tester);
    expect(find.byKey(const Key('staged-attachment-staged-0')), findsOneWidget);
    expect(find.text('photo.png'), findsOneWidget);

    await tester.tap(find.byKey(const Key('session-attach')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('attach-files')));
    await flush(tester);
    expect(find.byKey(const Key('staged-attachment-staged-1')), findsOneWidget);
    expect(find.text('notes.txt'), findsOneWidget);

    await tester.runAsync(() async {
      await tester.tap(find.byKey(const Key('session-send')));
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await flush(tester, 800);
    expect(backend.attachments['session-1'], hasLength(2));
    expect(backend.attachmentBytes['attachment-1'], png);
    expect(backend.promptBodies.last['attachment_ids'], ['attachment-1', 'attachment-2']);
    expect(backend.prompts['session-1']?.single.attachments, hasLength(2));
    expect(find.byKey(const Key('staged-attachment-staged-0')), findsNothing);
    expect(find.byKey(const Key('staged-attachment-staged-1')), findsNothing);
    await closeApp(tester, env.controller);
  });

  testWidgets('upload failure keeps staged attachments and shows error', (tester) async {
    final dir = Directory.systemTemp.createTempSync('crc-widget-upload-fail-');
    addTearDown(() {
      try {
        dir.deleteSync(recursive: true);
      } catch (_) {}
    });
    final docFile = File('${dir.path}/notes.txt')..writeAsStringSync('hello notes');
    final platform = FakePlatformFiles()
      ..files = [
        PickedFile(
          path: docFile.path,
          name: 'notes.txt',
          mime: 'text/plain',
          size: 11,
        ),
      ];
    final original = PlatformFiles.instance;
    PlatformFiles.instance = platform;
    addTearDown(() => PlatformFiles.instance = original);

    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..nextUploadStatus = 500
      ..nextUploadMessage = 'disk full';
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('session-attach')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('attach-files')));
    await flush(tester);
    await tester.enterText(find.byKey(const Key('session-composer')), 'Check this');
    await tester.runAsync(() async {
      await tester.tap(find.byKey(const Key('session-send')));
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await flush(tester, 800);
    expect(find.text('disk full'), findsOneWidget);
    expect(find.byKey(const Key('staged-attachment-staged-0')), findsOneWidget);
    expect(backend.promptBodies, isEmpty);

    await tester.runAsync(() async {
      await tester.tap(find.byKey(const Key('session-send')));
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await flush(tester, 800);
    expect(backend.attachmentBytes['attachment-1'], isNotNull);
    expect(backend.promptBodies.last['prompt'], 'Check this');
    expect(backend.promptBodies.last['attachment_ids'], ['attachment-1']);
    expect(find.byKey(const Key('staged-attachment-staged-0')), findsNothing);
    await closeApp(tester, env.controller);
  });

  testWidgets('conversation renders transcript images, documents, and tool result media', (tester) async {
    final dir = Directory.systemTemp.createTempSync('crc-widget-media-');
    addTearDown(() {
      try {
        dir.deleteSync(recursive: true);
      } catch (_) {}
    });
    final png = base64Decode(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
    );
    final platform = FakePlatformFiles();
    final original = PlatformFiles.instance;
    PlatformFiles.instance = platform;
    addTearDown(() => PlatformFiles.instance = original);
    final now = DateTime.now().millisecondsSinceEpoch;
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversations['session-1'] = [
        ConversationItem(
          kind: 'user_message',
          id: 'user:u1',
          tsMs: now,
          blocks: const [
            ConversationBlock(type: 'text', text: 'See attached'),
            ConversationBlock(
              type: 'image',
              mediaType: 'image/png',
              mediaId: 'img-1',
              byteSize: 68,
            ),
            ConversationBlock(
              type: 'document',
              mediaId: 'doc-1',
              name: 'notes.txt',
              mediaType: 'text/plain; charset=utf-8',
              byteSize: 11,
            ),
          ],
        ),
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(type: 'text', text: 'Checking'),
            ConversationBlock(
              type: 'tool_use',
              id: 'call_1',
              name: 'Read',
              input: {'file_path': 'a.png'},
            ),
          ],
          messageId: 'm1',
          tsMs: now + 1000,
        ),
        makeToolResult(
          'tool_result:tr1',
          'call_1',
          'see image',
          tsMs: now + 1500,
          imageCount: 1,
          media: const [MediaRef(id: 'tool-img', mediaType: 'image/png')],
        ),
      ];
    backend.mediaBytes['img-1'] = Uint8List.fromList(png);
    backend.mediaBytes['doc-1'] = Uint8List.fromList(utf8.encode('hello notes'));
    backend.mediaBytes['tool-img'] = Uint8List.fromList(png);
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester, 800);

    expect(find.byKey(const Key('media-image-img-1')), findsOneWidget);
    expect(find.text('notes.txt'), findsOneWidget);
    expect(find.byKey(const Key('document-doc-1')), findsOneWidget);

    await tester.tap(find.byKey(const Key('document-view-doc-1')));
    await flush(tester);
    expect(find.text('hello notes'), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Close'));
    await flush(tester);

    await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 100)));
    await flush(tester);
    await tester.tap(find.byKey(const Key('media-image-img-1')));
    await flush(tester);
    expect(find.byType(InteractiveViewer), findsOneWidget);
    await tester.tap(find.byTooltip('Close'));
    await flush(tester);

    await tester.tap(find.text('1 tool step'));
    await flush(tester);
    expect(find.byKey(const Key('media-image-tool-img')), findsOneWidget);

    await tester.tap(find.byKey(const Key('document-save-doc-1')));
    await flush(tester);
    expect(platform.saved.single.name, 'notes.txt');
    expect(utf8.decode(platform.saved.single.bytes), 'hello notes');
    await closeApp(tester, env.controller);
  });

  testWidgets('optimistic prompt bubble renders photo and document attachments', (tester) async {
    final png = base64Decode(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
    );
    final platform = FakePlatformFiles();
    final original = PlatformFiles.instance;
    PlatformFiles.instance = platform;
    addTearDown(() => PlatformFiles.instance = original);
    final now = DateTime.now();
    final image = AttachmentInfo(
      id: 'att-img',
      sessionId: 'session-1',
      filename: 'photo.png',
      mediaType: 'image/png',
      sizeBytes: png.length,
      sha256: 'x',
      createdAt: now,
      expiresAt: now.add(const Duration(days: 7)),
    );
    final document = AttachmentInfo(
      id: 'att-doc',
      sessionId: 'session-1',
      filename: 'report.pdf',
      mediaType: 'application/pdf',
      sizeBytes: 2048,
      sha256: 'y',
      createdAt: now,
      expiresAt: now.add(const Duration(days: 7)),
    );
    final backend = FakeBackend()..sessions = [makeSession(id: 'session-1')];
    backend.attachments['session-1'] = [image, document];
    backend.attachmentBytes['att-img'] = Uint8List.fromList(png);
    backend.attachmentBytes['att-doc'] = Uint8List.fromList([37, 80, 68, 70]);
    backend.prompts['session-1'] = [
      PromptRecord(
        id: 'prompt-att',
        sessionId: 'session-1',
        clientRequestId: 'req-att',
        prompt: 'Please inspect the attached file(s).',
        status: PromptStatus.confirmed,
        createdAt: now,
        updatedAt: now,
        submittedAt: now,
        confirmedAt: now,
        claudePromptId: 'claude-1',
        error: null,
        detail: null,
        attachments: [image, document],
      ),
    ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester, 800);

    expect(find.byKey(const Key('media-image-att-img')), findsOneWidget);
    expect(find.byKey(const Key('document-att-doc')), findsOneWidget);
    expect(find.text('report.pdf'), findsOneWidget);

    await tester.tap(find.byKey(const Key('document-save-att-doc')));
    await flush(tester);
    expect(platform.saved.single.name, 'report.pdf');
    expect(platform.saved.single.mime, 'application/pdf');
    expect(platform.saved.single.bytes, [37, 80, 68, 70]);
    await closeApp(tester, env.controller);
  });

  testWidgets('unavailable conversation shows fallback and load older works', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversationAvailable = false;
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    expect(find.text('Conversation unavailable'), findsOneWidget);
    expect(find.byKey(const Key('session-composer')), findsOneWidget);
    await closeApp(tester, env.controller);

    final base = DateTime.now();
    final backend2 = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversations['session-1'] = [
        for (var i = 0; i < 60; i++)
          makeUserMessage(
            'user:u$i',
            'Message $i',
            tsMs: base.add(Duration(seconds: i)).millisecondsSinceEpoch,
          ),
      ];
    final env2 = await createReadyEnv(backend: backend2);
    await pumpApp(tester, env2.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    expect(env2.controller.conversationFor('session-1').items, hasLength(50));
    expect(find.textContaining('Message 59'), findsOneWidget);
    await env2.controller.loadOlderConversation('session-1');
    await flush(tester);
    expect(env2.controller.conversationFor('session-1').items, hasLength(60));
    await closeApp(tester, env2.controller);
  });

  testWidgets('long-press text selection survives polling and controller rebuilds', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..conversations['session-1'] = [
        makeAssistantMessage(
          'assistant:m1',
          const [
            ConversationBlock(
              type: 'text',
              text: 'Copy this important message please',
            ),
          ],
          messageId: 'm1',
        ),
      ];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);

    final message = find.byKey(const Key('conversation-message-assistant:m1:block:0'));
    final editable = find.descendant(
      of: message,
      matching: find.byType(EditableText),
    );
    expect(editable, findsOneWidget);
    await tester.longPress(find.textContaining('Copy this important'));
    await tester.pump();
    final toolbar = find.byWidgetPredicate(
      (widget) => widget.runtimeType.toString().contains('TextSelectionToolbar'),
    );
    final initial = tester.state<EditableTextState>(editable);
    expect(initial.textEditingValue.selection.isCollapsed, isFalse);
    expect(toolbar, findsWidgets);

    await env.controller.refreshConversationDelta('session-1');
    await flush(tester);
    var current = tester.state<EditableTextState>(editable);
    expect(identical(initial, current), isTrue);
    expect(current.textEditingValue.selection.isCollapsed, isFalse);
    expect(current.widget.focusNode.hasFocus, isTrue);
    expect(toolbar, findsWidgets);

    await env.controller.refreshSessions();
    await flush(tester);
    current = tester.state<EditableTextState>(editable);
    expect(identical(initial, current), isTrue);
    expect(current.textEditingValue.selection.isCollapsed, isFalse);
    expect(current.widget.focusNode.hasFocus, isTrue);
    expect(toolbar, findsWidgets);

    env.realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 1000,
        sessionId: 'session-1',
        kind: 'SessionStarted',
        summary: 'session started',
        detail: null,
      ),
    );
    await flush(tester, 400);
    current = tester.state<EditableTextState>(editable);
    expect(identical(initial, current), isTrue);
    expect(current.textEditingValue.selection.isCollapsed, isFalse);
    expect(current.widget.focusNode.hasFocus, isTrue);
    expect(toolbar, findsWidgets);

    backend.conversations['session-1']!.add(
      makeUserMessage(
        'user:u2',
        'New message arrives while selecting',
        tsMs: DateTime.now().millisecondsSinceEpoch + 1000,
      ),
    );
    env.realtime.emitEvent(
      EventRecord(
        seq: 2,
        tsMs: 2000,
        sessionId: 'session-1',
        kind: 'AssistantTurnCompleted',
        summary: 'turn completed',
        detail: null,
      ),
    );
    await flush(tester, 500);
    current = tester.state<EditableTextState>(editable);
    expect(identical(initial, current), isTrue);
    expect(current.textEditingValue.selection.isCollapsed, isFalse);
    expect(current.widget.focusNode.hasFocus, isTrue);
    expect(toolbar, findsWidgets);

    await closeApp(tester, env.controller);
  });

  testWidgets('new session dialog lists projects and creates a session', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..projects = ['alpha', 'beta'];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('new-session-btn')));
    await flush(tester);
    expect(find.byKey(const Key('new-session-sheet')), findsOneWidget);
    expect(find.text('alpha'), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('new-session-prompt')),
      'Start the new task',
    );
    await tester.tap(find.byKey(const Key('new-session-submit')));
    await flush(tester);
    expect(backend.createSessionCalls, 1);
    expect(backend.createSessionBodies.last['project'], 'alpha');
    expect(backend.createSessionBodies.last['prompt'], 'Start the new task');
    expect(backend.createSessionBodies.last['client_request_id'], isNotEmpty);
    expect(env.controller.sessionById('session-new'), isNotNull);
    await closeApp(tester, env.controller);
  });

  testWidgets('new session pending response shows message', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1')]
      ..projects = ['alpha']
      ..createSessionPending = true;
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('new-session-btn')));
    await flush(tester);
    await tester.enterText(
      find.byKey(const Key('new-session-prompt')),
      'Start later',
    );
    await tester.tap(find.byKey(const Key('new-session-submit')));
    await flush(tester);
    expect(find.text('awaiting hooks'), findsOneWidget);
    await closeApp(tester, env.controller);
  });

  testWidgets('session archive confirms and removes session', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1', title: 'Archive me')];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    await tester.tap(find.byKey(const Key('session-card-session-1')));
    await flush(tester);
    await tester.tap(find.byKey(const Key('session-archive-btn')));
    await flush(tester);
    expect(find.text('Archive session?'), findsOneWidget);
    await tester.tap(find.byKey(const Key('archive-confirm')));
    await flush(tester);
    expect(backend.archiveCalls, 1);
    expect(env.controller.sessionById('session-1'), isNull);
    await closeApp(tester, env.controller);
  });

  testWidgets('SessionArchived event removes session locally', (tester) async {
    final backend = FakeBackend()
      ..sessions = [makeSession(id: 'session-1', title: 'Archived elsewhere')];
    final env = await createReadyEnv(backend: backend);
    await pumpApp(tester, env.controller);
    backend.sessions.clear();
    env.realtime.emitEvent(
      EventRecord(
        seq: 1,
        tsMs: 1000,
        sessionId: 'session-1',
        kind: 'SessionArchived',
        summary: 'Session archived',
        detail: null,
      ),
    );
    await flush(tester, 250);
    expect(env.controller.sessionById('session-1'), isNull);
    await closeApp(tester, env.controller);
  });
}
