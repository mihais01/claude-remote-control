import 'package:flutter/material.dart';

import '../app_scope.dart';
import '../controllers/app_controller.dart';
import '../models/models.dart';
import '../services/api_client.dart';
import '../utils/format.dart';
import '../widgets/common.dart';
import 'session_screen.dart';

enum _SessionFilter { all, running, waiting, completed, failed }

class DashboardTab extends StatefulWidget {
  const DashboardTab({super.key, required this.onOpenApprovals});

  final VoidCallback onOpenApprovals;

  @override
  State<DashboardTab> createState() => _DashboardTabState();
}

class _DashboardTabState extends State<DashboardTab> {
  final _searchController = TextEditingController();
  final Set<String> _collapsedFolders = {};
  _SessionFilter _filter = _SessionFilter.all;

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  Future<void> _openNewSession() async {
    final controller = AppScope.of(context);
    final result = await showModalBottomSheet<SessionCreationResult>(
      context: context,
      isScrollControlled: true,
      builder: (_) => _NewSessionSheet(controller: controller),
    );
    if (!mounted || result == null) return;
    if (result.isCreated && result.session != null) {
      await Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => SessionScreen(sessionId: result.session!.id),
        ),
      );
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            result.detail?.trim().isNotEmpty == true
                ? result.detail!.trim()
                : 'Session creation requested; it will appear when hooks report it.',
          ),
        ),
      );
    }
  }

  bool _matches(Session session) {
    final stateMatches = switch (_filter) {
      _SessionFilter.all => true,
      _SessionFilter.running => session.state == SessionState.running,
      _SessionFilter.waiting => session.state.isWaiting,
      _SessionFilter.completed =>
        session.state == SessionState.completed || session.state == SessionState.idle,
      _SessionFilter.failed => session.state == SessionState.failed ||
          session.state == SessionState.interrupted ||
          session.state == SessionState.disconnected,
    };
    if (!stateMatches) return false;
    final query = _searchController.text.trim().toLowerCase();
    if (query.isEmpty) return true;
    return [
      session.title,
      session.project,
      session.cwd,
      session.id,
      session.displayName,
    ].any((value) => value.toLowerCase().contains(query));
  }

  @override
  Widget build(BuildContext context) {
    final controller = AppScope.of(context);
    final theme = Theme.of(context);
    final sessions = controller.sessions.where(_matches).toList();
    final folders = _groupSessionsByFolder(sessions);
    final allFoldersCollapsed = folders.isNotEmpty &&
        folders.every((folder) => _collapsedFolders.contains(folder.id));
    final pending = controller.pendingInteractions.length;
    final running = controller.sessions
        .where((session) => session.state == SessionState.running)
        .length;
    final waiting = controller.sessions
        .where((session) => session.state.isWaiting)
        .length;
    final scheme = Theme.of(context).colorScheme;

    return RefreshIndicator(
      onRefresh: () async {
        await controller.refreshAll();
      },
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 24),
        children: [
          Row(
            children: [
              Expanded(
                child: _StatCard(label: 'Sessions', value: '${controller.sessions.length}'),
              ),
              const SizedBox(width: 10),
              Expanded(child: _StatCard(label: 'Running', value: '$running')),
              const SizedBox(width: 10),
              Expanded(child: _StatCard(label: 'Waiting', value: '$waiting')),
              const SizedBox(width: 10),
              Expanded(
                child: _StatCard(
                  label: 'Pending',
                  value: '$pending',
                  highlight: pending > 0,
                ),
              ),
            ],
          ),
          if (pending > 0) ...[
            const SizedBox(height: 14),
            Card(
              key: const Key('dashboard-pending-card'),
              color: scheme.tertiaryContainer,
              child: InkWell(
                borderRadius: BorderRadius.circular(16),
                onTap: widget.onOpenApprovals,
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: Row(
                    children: [
                      Icon(Icons.gpp_maybe_outlined,
                          color: scheme.onTertiaryContainer),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          '$pending permission request${pending == 1 ? '' : 's'} waiting for your decision',
                          style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                                color: scheme.onTertiaryContainer,
                                fontWeight: FontWeight.w600,
                              ),
                        ),
                      ),
                      Icon(Icons.chevron_right, color: scheme.onTertiaryContainer),
                    ],
                  ),
                ),
              ),
            ),
          ],
          const SizedBox(height: 16),
          Wrap(
            alignment: WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            children: [
              if (folders.isNotEmpty)
                OutlinedButton.icon(
                  key: const Key('collapse-all-folders-btn'),
                  onPressed: () => setState(() {
                    for (final folder in folders) {
                      if (allFoldersCollapsed) {
                        _collapsedFolders.remove(folder.id);
                      } else {
                        _collapsedFolders.add(folder.id);
                      }
                    }
                  }),
                  icon: Icon(
                    allFoldersCollapsed ? Icons.unfold_more : Icons.unfold_less,
                    size: 18,
                  ),
                  label: Text(allFoldersCollapsed ? 'Expand all' : 'Collapse all'),
                ),
              FilledButton.tonalIcon(
                key: const Key('new-session-btn'),
                onPressed: _openNewSession,
                icon: const Icon(Icons.add),
                label: const Text('New session'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          TextField(
            key: const Key('session-search'),
            controller: _searchController,
            onChanged: (_) => setState(() {}),
            textInputAction: TextInputAction.search,
            decoration: InputDecoration(
              hintText: 'Search sessions',
              prefixIcon: const Icon(Icons.search),
              suffixIcon: _searchController.text.isEmpty
                  ? null
                  : IconButton(
                      key: const Key('session-search-clear'),
                      tooltip: 'Clear search',
                      icon: const Icon(Icons.close),
                      onPressed: () {
                        _searchController.clear();
                        setState(() {});
                      },
                    ),
            ),
          ),
          const SizedBox(height: 12),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(
              children: [
                for (final filter in _SessionFilter.values)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: ChoiceChip(
                      key: Key('filter-${filter.name}'),
                      label: Text(switch (filter) {
                        _SessionFilter.all => 'All',
                        _SessionFilter.running => 'Running',
                        _SessionFilter.waiting => 'Waiting',
                        _SessionFilter.completed => 'Completed',
                        _SessionFilter.failed => 'Failed',
                      }),
                      selected: _filter == filter,
                      onSelected: (_) => setState(() => _filter = filter),
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 12),
          if (controller.backgroundError != null)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: ErrorBanner(controller.backgroundError!),
            ),
          if (sessions.isEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 24),
              child: EmptyState(
                icon: Icons.terminal_outlined,
                title: controller.sessions.isEmpty
                    ? 'No sessions yet'
                    : _searchController.text.trim().isNotEmpty
                        ? 'No sessions match your search'
                        : 'No sessions match this filter',
                message: controller.sessions.isEmpty
                    ? 'Start a Claude Code session on the workstation with hooks active.'
                    : _searchController.text.trim().isNotEmpty
                        ? 'Try a different name, project, path, or session ID.'
                        : null,
              ),
            )
          else
            for (final folder in folders) ...[
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Card(
                  key: Key('folder-group-${folder.slug}'),
                  margin: EdgeInsets.zero,
                  child: InkWell(
                    borderRadius: BorderRadius.circular(16),
                    onTap: () => setState(() {
                      if (!_collapsedFolders.add(folder.id)) {
                        _collapsedFolders.remove(folder.id);
                      }
                    }),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 10,
                      ),
                      child: Row(
                        children: [
                          Icon(
                            Icons.folder_outlined,
                            size: 20,
                            color: scheme.onSurfaceVariant,
                          ),
                          const SizedBox(width: 8),
                          Expanded(
                            child: Text(
                              folder.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: theme.textTheme.titleSmall
                                  ?.copyWith(fontWeight: FontWeight.w700),
                            ),
                          ),
                          const SizedBox(width: 8),
                          Container(
                            key: Key('folder-count-${folder.slug}'),
                            padding: const EdgeInsets.symmetric(
                              horizontal: 8,
                              vertical: 2,
                            ),
                            decoration: BoxDecoration(
                              color: scheme.surfaceContainerHighest,
                              borderRadius: BorderRadius.circular(10),
                            ),
                            child: Text(
                              '${folder.sessions.length}',
                              style: theme.textTheme.labelSmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                                fontWeight: FontWeight.w600,
                              ),
                            ),
                          ),
                          const SizedBox(width: 4),
                          Icon(
                            _collapsedFolders.contains(folder.id)
                                ? Icons.chevron_right
                                : Icons.expand_more,
                            size: 20,
                            color: scheme.onSurfaceVariant,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              if (!_collapsedFolders.contains(folder.id))
                for (final session in folder.sessions)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 10),
                    child: _SessionCard(
                      session: session,
                      pending:
                          controller.interactionsForSession(session.id).isNotEmpty,
                      onTap: () {
                        Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) =>
                                SessionScreen(sessionId: session.id),
                          ),
                        );
                      },
                    ),
                  ),
            ],
        ],
      ),
    );
  }
}

class _NewSessionSheet extends StatefulWidget {
  const _NewSessionSheet({required this.controller});

  final AppController controller;

  @override
  State<_NewSessionSheet> createState() => _NewSessionSheetState();
}

class _NewSessionSheetState extends State<_NewSessionSheet> {
  final _promptController = TextEditingController();
  List<String> _projects = const [];
  String? _selectedProject;
  String? _error;
  bool _loading = true;
  bool _submitting = false;

  @override
  void initState() {
    super.initState();
    _loadProjects();
  }

  @override
  void dispose() {
    _promptController.dispose();
    super.dispose();
  }

  Future<void> _loadProjects() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final projects = await widget.controller.fetchProjects();
      if (!mounted) return;
      setState(() {
        _projects = projects;
        _selectedProject = projects.isEmpty ? null : projects.first;
        _loading = false;
      });
    } on ApiException catch (error) {
      if (!mounted || error.isUnauthorized) return;
      setState(() {
        _loading = false;
        _error = error.message;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _loading = false;
        _error = 'Could not load Claude Desktop projects.';
      });
    }
  }

  Future<void> _submit() async {
    final project = _selectedProject;
    final prompt = _promptController.text.trim();
    if (project == null || prompt.isEmpty || _submitting) return;
    setState(() {
      _submitting = true;
      _error = null;
    });
    try {
      final result = await widget.controller.createSession(
        project: project,
        prompt: prompt,
      );
      if (!mounted) return;
      Navigator.of(context).pop(result);
    } on ApiException catch (error) {
      if (!mounted || error.isUnauthorized) return;
      setState(() {
        _submitting = false;
        _error = error.message;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _submitting = false;
        _error = 'Could not create the session.';
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;
    return SafeArea(
      child: Padding(
        key: const Key('new-session-sheet'),
        padding: EdgeInsets.fromLTRB(16, 16, 16, 16 + bottomInset),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'New session',
              style: theme.textTheme.titleMedium
                  ?.copyWith(fontWeight: FontWeight.w700),
            ),
            const SizedBox(height: 4),
            Text(
              'Choose a Claude Desktop project and send the first prompt.',
              style: theme.textTheme.bodySmall
                  ?.copyWith(color: theme.colorScheme.onSurfaceVariant),
            ),
            const SizedBox(height: 12),
            if (_loading)
              const Padding(
                padding: EdgeInsets.all(16),
                child: Center(child: CircularProgressIndicator()),
              )
            else if (_projects.isEmpty)
              Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (_error != null) ErrorBanner(_error!),
                  const SizedBox(height: 8),
                  const Text('No Claude Desktop projects were found.'),
                  const SizedBox(height: 8),
                  OutlinedButton(
                    key: const Key('new-session-retry'),
                    onPressed: _loadProjects,
                    child: const Text('Retry'),
                  ),
                ],
              )
            else ...[
              DropdownButtonFormField<String>(
                key: const Key('new-session-project'),
                initialValue: _selectedProject,
                decoration: const InputDecoration(labelText: 'Project'),
                items: [
                  for (final project in _projects)
                    DropdownMenuItem(value: project, child: Text(project)),
                ],
                onChanged: _submitting
                    ? null
                    : (value) => setState(() => _selectedProject = value),
              ),
              const SizedBox(height: 10),
              TextField(
                key: const Key('new-session-prompt'),
                controller: _promptController,
                enabled: !_submitting,
                minLines: 3,
                maxLines: 6,
                maxLength: 100000,
                decoration: const InputDecoration(
                  labelText: 'First prompt',
                  counterText: '',
                ),
              ),
              if (_error != null) ...[
                ErrorBanner(_error!),
                const SizedBox(height: 8),
              ],
              const SizedBox(height: 10),
              FilledButton.icon(
                key: const Key('new-session-submit'),
                onPressed: _submitting ? null : _submit,
                icon: _submitting
                    ? const SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.send_outlined),
                label: Text(_submitting ? 'Creating…' : 'Create session'),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

class _StatCard extends StatelessWidget {
  const _StatCard({
    required this.label,
    required this.value,
    this.highlight = false,
  });

  final String label;
  final String value;
  final bool highlight;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              label.toUpperCase(),
              style: Theme.of(context).textTheme.labelSmall?.copyWith(
                    color: highlight ? scheme.tertiary : scheme.onSurfaceVariant,
                    letterSpacing: 0.4,
                  ),
            ),
            const SizedBox(height: 2),
            Text(
              value,
              style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                    fontWeight: FontWeight.w700,
                    color: highlight ? scheme.tertiary : scheme.onSurface,
                    fontFeatures: const [FontFeature.tabularFigures()],
                  ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SessionCard extends StatelessWidget {
  const _SessionCard({
    required this.session,
    required this.pending,
    required this.onTap,
  });

  final Session session;
  final bool pending;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final scheme = theme.colorScheme;
    return Card(
      key: Key('session-card-${session.id}'),
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Expanded(
                    child: Text(
                      session.displayName,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: theme.textTheme.titleSmall
                          ?.copyWith(fontWeight: FontWeight.w700),
                    ),
                  ),
                  const SizedBox(width: 8),
                  SessionStateBadge(session.state),
                ],
              ),
              if (session.cwd.isNotEmpty) ...[
                const SizedBox(height: 3),
                Text(
                  session.cwd,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall?.copyWith(
                    fontFamily: 'monospace',
                    color: scheme.onSurfaceVariant,
                  ),
                ),
              ],
              if (pending) ...[
                const SizedBox(height: 8),
                StatusBadge(
                  label: 'PERMISSION NEEDED',
                  color: scheme.tertiary,
                  icon: Icons.gpp_maybe_outlined,
                ),
              ],
              if (session.currentTool != null) ...[
                const SizedBox(height: 6),
                Text(
                  'Tool: ${session.currentTool}',
                  style: theme.textTheme.bodySmall?.copyWith(
                    fontFamily: 'monospace',
                    color: scheme.onSurfaceVariant,
                  ),
                ),
              ],
              if (session.lastPrompt.isNotEmpty) ...[
                const SizedBox(height: 8),
                Text(
                  'Prompt',
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
                Text(
                  session.lastPrompt,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall,
                ),
              ],
              if (session.lastAssistant.isNotEmpty) ...[
                const SizedBox(height: 6),
                Text(
                  'Latest response',
                  style: theme.textTheme.labelSmall
                      ?.copyWith(color: scheme.onSurfaceVariant),
                ),
                Text(
                  session.lastAssistant,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.bodySmall,
                ),
              ],
              const SizedBox(height: 8),
              Row(
                children: [
                  Text(
                    'session ${session.shortId}',
                    style: theme.textTheme.bodySmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  const Spacer(),
                  Text(
                    'active ${formatRelative(session.lastActivity)}',
                    style: theme.textTheme.bodySmall
                        ?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _FolderGroup {
  _FolderGroup({
    required this.id,
    required this.slug,
    required this.name,
  });

  final String id;
  final String slug;
  final String name;
  final List<Session> sessions = [];
}

String _folderSlug(String value) {
  final slug = value
      .toLowerCase()
      .replaceAll(RegExp(r'[^a-z0-9]+'), '-')
      .replaceAll(RegExp(r'^-+|-+$'), '');
  return slug.isEmpty ? 'other' : slug;
}

String _folderNameFor(Session session) {
  final project = session.project.trim();
  if (project.isNotEmpty) return project;
  final parts = session.cwd
      .trim()
      .replaceAll('\\', '/')
      .split('/')
      .where((part) => part.isNotEmpty)
      .toList(growable: false);
  return parts.isEmpty ? 'Other' : parts.last;
}

List<_FolderGroup> _groupSessionsByFolder(List<Session> sessions) {
  final groups = <String, _FolderGroup>{};
  for (final session in sessions) {
    final name = _folderNameFor(session);
    final id = name.toLowerCase();
    final group = groups.putIfAbsent(
      id,
      () => _FolderGroup(
        id: id,
        slug: _folderSlug(name),
        name: name,
      ),
    );
    group.sessions.add(session);
  }
  final result = groups.values.toList(growable: false);
  for (final group in result) {
    group.sessions.sort((a, b) {
      final byActivity = b.lastActivity.compareTo(a.lastActivity);
      if (byActivity != 0) return byActivity;
      return a.id.compareTo(b.id);
    });
  }
  result.sort((a, b) {
    final byActivity =
        b.sessions.first.lastActivity.compareTo(a.sessions.first.lastActivity);
    if (byActivity != 0) return byActivity;
    return a.name.toLowerCase().compareTo(b.name.toLowerCase());
  });
  return result;
}
