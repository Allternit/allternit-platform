package com.allternit.feature.projects

/** Named regression boundary: a revoked/cleared/account-switched shelf cannot be repopulated by an old response. */
internal class SpaceLoadBoundary(private val accountKey: String?) {
    private var generation = 0L
    fun invalidate() { generation++ }
    fun ticket() = generation
    fun accepts(ticket: Long, currentAccountKey: String?) = accountKey != null && accountKey == currentAccountKey && ticket == generation
}

internal data class ProjectPlacementTarget(val projectId: String, val runtime: Boolean) {
    companion object {
        fun forProject(project: LibraryProject) = ProjectPlacementTarget(
            if (project.onAccount) project.nativeId else project.canonicalProjectId,
            runtime = !project.onAccount,
        )
    }
}
