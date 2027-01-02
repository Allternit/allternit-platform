//! Public HTML follows the app release, never the latest draft or a viewer install.
use super::*;
use sqlx::PgConnection;

#[path = "site_domains.rs"]
mod domains;

pub(super) fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route(
            "/api/v2/artifacts/:id/site/domains",
            get(domains::list).post(domains::connect),
        )
        .route(
            "/api/v2/artifacts/:id/site/domains/:key",
            axum::routing::delete(domains::disconnect),
        )
        .route(
            "/api/v2/artifacts/:id/site/domains/:key/check",
            axum::routing::post(domains::check),
        )
        .route("/api/v2/artifacts/:id/site", get(settings).put(configure))
        .route("/api/v2/public/sites/:host", get(public))
        .route("/api/v2/public/sites/:host/managed", get(managed))
        .route("/api/v2/public/site-capabilities", get(catalog))
        .layer(DefaultBodyLimit::max(8192))
        .layer(axum::middleware::map_response(
            |mut response: Response| async move {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, no-store"),
                );
                response.headers_mut().insert(
                    "x-content-type-options",
                    HeaderValue::from_static("nosniff"),
                );
                response
            },
        ))
}

#[derive(serde::Serialize)]
struct Capability {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    requires: &'static [&'static str],
    operations: &'static [&'static str],
    example: &'static str,
}

const CATALOG: &[Capability] = &[
    Capability {
        id: "forms",
        title: "Forms",
        description: "Send answers to a connected form.",
        requires: &[],
        operations: &[],
        example: "await window.Allternit.submit(formKey, answers)",
    },
    Capability {
        id: "requests",
        title: "Requests",
        description: "Start a request, estimate it, submit it and track progress.",
        requires: &[],
        operations: &["begin", "estimate", "submit", "status", "issue", "journey"],
        example: "await window.Allternit.call('begin', { form: formKey })",
    },
    Capability {
        id: "schedule",
        title: "Scheduling",
        description: "Find availability and reserve a time.",
        requires: &[],
        operations: &["availability", "book_slot"],
        example: "await window.Allternit.call('availability', { days: 7 })",
    },
    Capability {
        id: "media",
        title: "Media",
        description: "Upload, view and manage request files.",
        requires: &[],
        operations: &[
            "media_begin",
            "media_chunk",
            "media_finish",
            "media_list",
            "media_read",
            "media_retry",
            "media_delete",
        ],
        example: "await window.Allternit.call('media_list', { session })",
    },
    Capability {
        id: "analysis",
        title: "Analysis",
        description: "Request analysis and check its result.",
        requires: &["requests"],
        operations: &["analyze", "analysis_get"],
        example: "await window.Allternit.call('analysis_get', { session })",
    },
    Capability {
        id: "sign",
        title: "Agreements",
        description: "Sign a request agreement with consent.",
        requires: &["requests"],
        operations: &["sign_agreement"],
        example: "await window.Allternit.call('sign_agreement', { ...agreement, session })",
    },
    Capability {
        id: "feedback",
        title: "Feedback",
        description: "Collect a review for a completed service.",
        requires: &["requests"],
        operations: &["service_review"],
        example: "await window.Allternit.call('service_review', { ...review, session })",
    },
    Capability {
        id: "showcase",
        title: "Showcase",
        description: "Display published photos and testimonials.",
        requires: &["media"],
        operations: &["gallery", "testimonials"],
        example: "await window.Allternit.call('gallery', {})",
    },
];

async fn catalog() -> Json<Value> {
    Json(json!({"capabilities":CATALOG}))
}

fn grants_valid(ids: &[String], bound: bool, service: bool) -> bool {
    let has = |id: &str| ids.iter().any(|s| s == id);
    if !bound {
        return ids.is_empty();
    }
    if !service {
        return ids.is_empty() || (ids.len() == 1 && has("forms"));
    }
    ["requests", "schedule", "media"].iter().all(|id| has(id))
        && ids.iter().enumerate().all(|(i, id)| {
            !ids[..i].contains(id)
                && CATALOG
                    .iter()
                    .any(|c| c.id == id && c.requires.iter().all(|dep| has(dep)))
        })
}

#[derive(FromRow)]
struct Site {
    artifact_id: String,
    owner_id: String,
    revision: i64,
    enabled: bool,
    host: String,
    form_handle: Option<String>,
    form_artifact_id: Option<String>,
    workspace_id: Option<String>,
    capabilities: Vec<String>,
}

impl Site {
    fn owner_view(&self, version: Option<i32>, eligible: bool) -> Json<Value> {
        Json(
            json!({"revision":self.revision,"enabled":self.enabled,"host":self.host,
            "form_handle":self.form_handle,"capabilities":self.capabilities,"version":version,"eligible":eligible}),
        )
    }
}

#[derive(FromRow)]
struct Release {
    id: String,
    owner_id: String,
    slug: String,
    version: Option<i32>,
    compatible: bool,
}

// Body access is separate and last. In particular a private form source never
// participates in an artifact_versions query.
async fn release(db: &mut PgConnection, id: &str) -> Result<Release> {
    sqlx::query_as::<_,Release>(
        "SELECT a.id,a.owner_id,coalesce(app_slug,'') AS slug,app_pinned_version AS version,
          coalesce(visibility='link' AND app_permission_tier='browser' AND app_install_scope='link'
            AND app_slug ~ '^[a-z0-9]{16}$' AND app_pinned_version BETWEEN 1 AND current_version
            AND app_capability_snapshot IS NOT NULL
            AND NOT EXISTS (SELECT FROM hosted_forms f WHERE f.artifact_id=a.id AND f.managed)
            AND EXISTS (SELECT FROM artifact_versions v WHERE v.artifact_id=a.id
              AND v.version=a.app_pinned_version AND a.visibility='link'
              AND v.body_format='text/html' AND octet_length(v.body) BETWEEN 1 AND $2),false) AS compatible
         FROM artifacts a WHERE a.id=$1")
        .bind(id).bind(MAX_BODY_BYTES as i32).fetch_optional(db).await?.ok_or_else(ArtifactError::not_found)
}

// Same link policy as hosted_forms::allowed, within the resolver's snapshot.
async fn allowed(db: &mut PgConnection, id: &str) -> Result<bool> {
    // Judged on what the owner approved for the live version, so a waiting
    // draft can't take the site or its form offline.
    let row = sqlx::query_as::<_, (String, String, Option<String>, Value, Option<Value>, bool, bool)>(
        "SELECT kind,owner_id,org_id,capabilities,app_capability_snapshot,app_permission_tier IS NOT NULL,
          coalesce(app_pinned_version<>current_version,false) FROM artifacts WHERE id=$1 AND NOT EXISTS
         (SELECT FROM share_links WHERE artifact_id=$1 AND status='killed')",
    )
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let Some((kind, owner_id, org_id, declared, approved, is_app, waiting)) = row else {
        return Ok(false);
    };
    let capabilities = live_capabilities(&declared, approved.as_ref(), is_app, waiting);
    let org = if let Some(org_id) = &org_id {
        let settings=sqlx::query_as::<_,(bool,bool,Value)>(
            "SELECT enabled,external_sharing,allowed_external FROM org_artifact_settings WHERE org_id=$1")
            .bind(org_id).fetch_optional(db).await?;
        let mut org = OrgSettings::default();
        if let Some((enabled, external, allowed)) = settings {
            if !enabled {
                return Ok(false);
            }
            org.external_sharing = external;
            org.allowed_external = allowed
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
        }
        Some(org)
    } else {
        None
    };
    let subject = SharingSubject {
        artifact_id: id,
        kind: &kind,
        owner_id: &owner_id,
        org_id: org_id.as_deref(),
        capabilities: &capabilities,
    };
    Ok(policy(&subject, org.as_ref()).link_allowed)
}

#[derive(FromRow, Default)]
struct Binding {
    source: Option<String>,
    workspace: Option<String>,
    service: bool,
}

async fn binding(
    db: &mut PgConnection,
    app: &Release,
    handle: Option<&str>,
) -> Result<Option<Binding>> {
    let Some(handle) = handle else {
        return Ok(Some(Binding::default()));
    };
    // Generic forms keep their independent write-only publication, including
    // forms on private apps. Only provisioning can nominate a managed alias.
    let form=sqlx::query_as::<_,Binding>(
        "SELECT f.artifact_id AS source,CASE WHEN f.managed THEN w.id END AS workspace,
                coalesce(c.enabled,false) AS service
         FROM hosted_forms f JOIN artifacts a ON a.id=f.artifact_id
         LEFT JOIN svc_config c ON c.artifact_id=f.artifact_id AND c.enabled
         LEFT JOIN dl_workspaces w ON w.id=f.destination->>'workspace' AND w.deleted_at IS NULL
         WHERE f.enabled AND f.handle=$1 AND (
           (NOT f.managed AND a.owner_id=$2 AND a.app_slug=f.handle AND a.app_pinned_version IS NOT NULL
             AND f.destination IS NULL AND c.artifact_id IS NULL)
           OR (f.managed AND f.artifact_id<>$3 AND jsonb_typeof(f.destination->'owner')='string' AND f.destination->>'owner'=$2
             AND f.handle ~ '^[a-z0-9][a-z0-9-]{1,61}[a-z0-9]$' AND f.handle NOT LIKE 'site-%' AND f.handle NOT LIKE 'crew-%' AND f.handle !~ '^[a-z0-9]{16}$'
             AND NOT EXISTS (SELECT FROM artifacts WHERE app_slug=f.handle)
             AND EXISTS (SELECT FROM dl_members WHERE workspace_id=w.id AND user_id=$2 AND role='owner')
             AND (c.artifact_id IS NULL OR c.workspace_id=w.id)))")
        .bind(handle).bind(&app.owner_id).bind(&app.id).fetch_optional(&mut *db).await?;
    if let Some(source) = form.as_ref().and_then(|f| f.source.as_deref()) {
        if !allowed(db, source).await? {
            return Ok(None);
        }
    }
    Ok(form)
}

fn host_for(app: &Release, handle: Option<&str>, binding: &Binding) -> String {
    if binding.workspace.is_some() {
        handle.unwrap_or_default().to_owned()
    } else if app.slug.is_empty() {
        String::new()
    } else {
        format!("site-{}", app.slug)
    }
}

async fn eligible(db: &mut PgConnection, app: &Release, site: &Site) -> Result<bool> {
    if !app.compatible || app.owner_id != site.owner_id || !allowed(db, &app.id).await? {
        return Ok(false);
    }
    // A 32-hex label is an app bundle host (apps contract §0.2.1); a site never takes one.
    if crate::services::app_bundles::is_bundle_host_label(&site.host) {
        return Ok(false);
    }
    let Some(form) = binding(db, app, site.form_handle.as_deref()).await? else {
        return Ok(false);
    };
    if form.source != site.form_artifact_id
        || form.workspace != site.workspace_id
        || site.host != host_for(app, site.form_handle.as_deref(), &form)
        || !grants_valid(&site.capabilities, site.form_handle.is_some(), form.service)
    {
        return Ok(false);
    }
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM share_links WHERE subdomain=$1)
          AND NOT EXISTS(SELECT FROM hosted_forms WHERE handle=$1 AND artifact_id IS DISTINCT FROM $2)
          AND NOT EXISTS(SELECT FROM hosted_sites WHERE enabled AND host=$1 AND artifact_id<>$3)",
    )
    .bind(&site.host)
    .bind(&site.form_artifact_id)
    .bind(&app.id)
    .fetch_one(db)
    .await?)
}

async fn snapshot(db: &PgPool) -> Result<sqlx::Transaction<'_, sqlx::Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn owned(
    db: &mut PgConnection,
    id: &str,
    who: &Caller,
    lock: bool,
) -> Result<(Release, Site)> {
    // Access::Owner is exactly owner_id == caller.id. Workspace membership
    // grants no access to the source account. Serialize even the first PUT.
    let sql = if lock {
        "SELECT id FROM artifacts WHERE id=$1 AND owner_id=$2 FOR UPDATE"
    } else {
        "SELECT id FROM artifacts WHERE id=$1 AND owner_id=$2"
    };
    sqlx::query(sql)
        .bind(id)
        .bind(&who.id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
    let app = release(db, id).await?;
    let site = sqlx::query_as::<_, Site>("SELECT * FROM hosted_sites WHERE artifact_id=$1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .unwrap_or_else(|| Site {
            artifact_id: id.into(),
            owner_id: who.id.clone(),
            revision: 0,
            enabled: false,
            host: host_for(&app, None, &Binding::default()),
            form_handle: None,
            form_artifact_id: None,
            workspace_id: None,
            capabilities: vec![],
        });
    Ok((app, site))
}

async fn settings(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    let mut tx = snapshot(&state.db).await?;
    let (app, site) = owned(&mut tx, &id, &who, false).await?;
    let valid = eligible(&mut tx, &app, &site).await?;
    tx.commit().await?;
    Ok(site.owner_view(app.version, valid))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    revision: i64,
    enabled: bool,
    expected_version: Option<i32>,
    form_handle: Option<String>,
    capabilities: Vec<String>,
}

fn stale() -> ArtifactError {
    ArtifactError::coded(
        StatusCode::CONFLICT,
        "site_conflict",
        "Refresh the site and check the published version and address.",
    )
}

fn invalid() -> ArtifactError {
    ArtifactError::unprocessable(
        "site_unavailable",
        "Check the public browser release, form connection and selected capabilities.",
    )
}

async fn configure(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>> {
    let who = caller(&state, &headers).await?;
    // Enabling, disabling and capabilities decide what the public can reach.
    if !who.is_person() {
        return Err(session_required());
    }
    let change: Change = parse_json(&body)?;
    let mut tx = state.db.begin().await?;
    let (app, mut site) = owned(&mut tx, &id, &who, true).await?;
    if site.revision != change.revision {
        return Err(stale());
    }
    if change.enabled {
        if app.version.is_none() || app.version != change.expected_version {
            return Err(stale());
        }
        let form = binding(&mut tx, &app, change.form_handle.as_deref())
            .await?
            .ok_or_else(invalid)?;
        site.host = host_for(&app, change.form_handle.as_deref(), &form);
        site.form_handle = change.form_handle;
        site.form_artifact_id = form.source;
        site.workspace_id = form.workspace;
        site.capabilities = change.capabilities;
    } else if site.revision == 0 {
        // No record or address is needed to disable a never-published app.
        let valid = eligible(&mut tx, &app, &site).await?;
        tx.commit().await?;
        return Ok(site.owner_view(app.version, valid));
    } else if app.slug.len() == 16
        && app
            .slug
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        // Drop the connection without requiring its destination to remain valid.
        site.host = host_for(&app, None, &Binding::default());
        site.form_handle = None;
        site.form_artifact_id = None;
        site.workspace_id = None;
        site.capabilities.clear();
    }
    site.enabled = change.enabled;
    site.owner_id = who.id;
    let valid = eligible(&mut tx, &app, &site).await?;
    if site.enabled && !valid {
        return Err(invalid());
    }
    let saved=sqlx::query_scalar::<_,i64>(
        "INSERT INTO hosted_sites(artifact_id,owner_id,enabled,host,form_handle,form_artifact_id,workspace_id,capabilities)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT(artifact_id) DO UPDATE SET revision=hosted_sites.revision+1,
         owner_id=excluded.owner_id,enabled=excluded.enabled,host=excluded.host,
         form_handle=excluded.form_handle,form_artifact_id=excluded.form_artifact_id,
         workspace_id=excluded.workspace_id,capabilities=excluded.capabilities
         WHERE hosted_sites.revision=$9 RETURNING revision")
        .bind(&id).bind(&site.owner_id).bind(site.enabled).bind(&site.host).bind(&site.form_handle)
        .bind(&site.form_artifact_id).bind(&site.workspace_id).bind(&site.capabilities).bind(site.revision)
        .fetch_optional(&mut *tx).await;
    site.revision = match saved {
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23505") => {
            return Err(stale())
        }
        other => other?.ok_or_else(stale)?,
    };
    tx.commit().await?;
    Ok(site.owner_view(app.version, valid))
}

async fn resolve(db: &mut PgConnection, host: &str) -> Result<(Site, i32)> {
    let site = sqlx::query_as::<_, Site>("SELECT * FROM hosted_sites WHERE host=$1 AND enabled")
        .bind(host)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
    let app = release(db, &site.artifact_id).await?;
    if !eligible(db, &app, &site).await? {
        return Err(ArtifactError::not_found());
    }
    Ok((site, app.version.ok_or_else(ArtifactError::not_found)?))
}

#[derive(Deserialize)]
struct Projection {
    metadata: Option<u8>,
}

// Resolve existing business addresses from provisioning data. A disabled
// address stays reserved and cannot fall through to the signed-in shell.
async fn managed(
    State(state): State<Arc<ApiState>>,
    Path(host): Path<String>,
) -> Result<StatusCode> {
    let required = sqlx::query_scalar::<_, bool>(
        "SELECT site_required FROM hosted_forms WHERE managed AND handle=$1",
    )
    .bind(host)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(ArtifactError::not_found)?;
    Ok(if required {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::OK
    })
}

async fn public(
    State(state): State<Arc<ApiState>>,
    Path(host): Path<String>,
    Query(query): Query<Projection>,
) -> Result<Json<Value>> {
    let mut tx = snapshot(&state.db).await?;
    // Resolve the exact artifact in the same snapshot as publication and grants.
    let (site, version) = if host.contains('.') {
        if !domains::valid(&host) {
            return Err(ArtifactError::not_found());
        }
        let label = sqlx::query_scalar::<_, String>(
            "SELECT s.host FROM hosted_sites s
             JOIN hosted_site_domains d USING (artifact_id) WHERE d.hostname=$1
             AND d.claimed AND d.phase='active' AND d.valid_until>now() AND s.enabled",
        )
        .bind(&host)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(ArtifactError::not_found)?;
        resolve(&mut tx, &label).await?
    } else {
        resolve(&mut tx, &host).await?
    };
    let mut out =
        json!({"version":version,"form_handle":site.form_handle,"capabilities":site.capabilities});
    if query.metadata != Some(1) {
        let html=sqlx::query_scalar::<_,String>(
            "SELECT v.body FROM artifact_versions v JOIN artifacts a ON a.id=v.artifact_id
             WHERE a.id=$1 AND a.visibility='link' AND v.version=$2 AND a.app_pinned_version=v.version
               AND v.body_format='text/html'")
            .bind(&site.artifact_id).bind(version).fetch_optional(&mut *tx).await?.ok_or_else(ArtifactError::not_found)?;
        out["html"] = Value::String(html);
    }
    tx.commit().await?;
    if query.metadata != Some(1) {
        domains::record_read(&state.db, site.artifact_id);
    }
    Ok(Json(out))
}

// Called before any public service side effects, even on direct API requests.
// None is a service asset, covered by the mandatory requests capability.
pub(crate) async fn authorize_service(
    db: &PgPool,
    handle: &str,
    source: &str,
    op: Option<&str>,
) -> Result<()> {
    let mut tx = snapshot(db).await?;
    let required=sqlx::query_scalar::<_,bool>(
        "SELECT site_required OR EXISTS(SELECT FROM hosted_sites WHERE form_artifact_id=$1 AND workspace_id IS NOT NULL)
         FROM hosted_forms WHERE artifact_id=$1 AND handle=$2 AND enabled")
        .bind(source).bind(handle).fetch_optional(&mut *tx).await?.ok_or_else(ArtifactError::not_found)?;
    if required {
        let (site, _) = resolve(&mut tx, handle).await?;
        if site.form_artifact_id.as_deref() != Some(source)
            || site.workspace_id.is_none()
            || !CATALOG.iter().any(|c| {
                site.capabilities.iter().any(|id| id == c.id)
                    && op.map_or(c.id == "requests", |name| c.operations.contains(&name))
            })
        {
            return Err(ArtifactError::not_found());
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::{
        service, share_links,
        test_support::{test_state, MockGateway},
    };
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const OWNER: &str = "/api/v2/artifacts/web/site";
    const SITE: &str = "/api/v2/public/sites/site-abcdefghijklmnop";
    const MANAGED: &str = "/api/v2/public/sites/sample-service";
    const SERVICE: &str = "/api/v2/public/forms/sample-service/service";

    async fn run(db: &PgPool, sql: &str) {
        sqlx::raw_sql(sql).execute(db).await.unwrap();
    }

    async fn setup() -> (Router, PgPool) {
        let mut state = test_state(Arc::new(MockGateway::new(None, vec![]))).await;
        for sql in [
            include_str!("../../migrations_pg/085_artifacts_v2.sql"),
            include_str!("../../migrations_pg/109_artifact_library_archive.sql"),
            include_str!("../../migrations_pg/161_apps_mcp_2026.sql"),
            include_str!("../../migrations_pg/166_plan_artifacts.sql"),
            "SELECT set_config('search_path',current_schema() || ',public',false)",
            include_str!("../../migrations_pg/184_delivery.sql"),
            "SELECT set_config('search_path',current_schema(),false)",
            include_str!("../../migrations_pg/192_hosted_app_updates.sql"),
            include_str!("../../migrations_pg/194_hosted_app_forms.sql"),
            include_str!("../../migrations_pg/195_service_requests.sql"),
            include_str!("../../migrations_pg/200_hosted_sites.sql"),
            include_str!("../../migrations_pg/207_hosted_site_domains.sql"),
            include_str!("../../migrations_pg/212_app_update_mode.sql"),
            r#"INSERT INTO artifacts(id,owner_id,kind,title,visibility,app_slug,app_pinned_version,
                 app_permission_tier,app_install_scope,app_capability_snapshot)
               VALUES('web','alice','page','Site','link','abcdefghijklmnop',1,'browser','link','{"export_mcp":false}'),
                     ('source','system:source','page','Internal','private','qrstuvwxyz012345',1,'browser','private','{}');
               INSERT INTO artifact_versions(artifact_id,version,body,body_format,size_bytes,sha256,author_id)
               VALUES ('web',1,'<p>one</p>','text/html',10,'a','alice'),
                      ('source',1,'private shell','text/html',13,'b','system:source');
               INSERT INTO dl_workspaces(id,name,brand_name,created_by) VALUES('ws','Sample','Sample','alice');
               INSERT INTO dl_members(workspace_id,user_id,role) VALUES('ws','alice','owner'),('ws','bob','owner');
               INSERT INTO hosted_forms(artifact_id,handle,enabled,spec,managed,destination)
                 VALUES('source','sample-service',true,'{}',true,'{"owner":"alice","workspace":"ws"}');
               INSERT INTO svc_config(artifact_id,workspace_id,enabled,config,catalog)
                 VALUES('source','ws',true,'{"public":{}}',decode('01','hex'));"#,
        ] {
            run(&state.db, sql).await
        }
        // The default test pool has one connection. Use the same isolated
        // schema with two real connections for competing owner requests.
        let schema: String = sqlx::query_scalar("SELECT current_schema()")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let db = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .after_connect(move |conn, _| {
                let sql = format!("SET search_path TO {schema}");
                Box::pin(async move {
                    sqlx::query(&sql).execute(conn).await?;
                    Ok(())
                })
            })
            .connect_with((*state.db.connect_options()).clone())
            .await
            .unwrap();
        Arc::get_mut(&mut state).unwrap().db = db.clone();
        (
            super::super::routes()
                .merge(service::routes())
                .with_state(state),
            db,
        )
    }

    async fn call(
        router: &Router,
        method: &str,
        path: &str,
        user: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .uri(path)
            .method(method)
            .header("content-type", "application/json");
        if let Some(id) = user {
            req = req.header("x-test-caller", json!({"id":id}).to_string())
        }
        let res = router
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = res.status();
        if path.starts_with("/api/v2/public/sites/") {
            assert!(res.headers()[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store"));
        }
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
    async fn read(router: &Router, path: &str) -> (StatusCode, Value) {
        call(router, "GET", path, None, Value::Null).await
    }
    fn change(revision: i64) -> Value {
        json!({"revision":revision,"enabled":true,"expected_version":1,"form_handle":null,"capabilities":[]})
    }
    async fn put(router: &Router, v: Value) -> (StatusCode, Value) {
        call(router, "PUT", OWNER, Some("alice"), v).await
    }

    #[tokio::test]
    async fn custom_domain_requires_owner_proof_current_lease_and_live_site() {
        let (r, db) = setup().await;
        assert_eq!(put(&r, change(0)).await.0, StatusCode::OK);
        let settings = format!("{OWNER}/domains");
        let path = "/api/v2/public/sites/store.brand.org";
        let key = "00000000-0000-4000-8000-000000000001";
        run(&db, "INSERT INTO hosted_site_domains(id,artifact_id,hostname,proof)
             VALUES ('00000000-0000-4000-8000-000000000001','web','store.brand.org','00000000-0000-4000-8000-000000000002')").await;
        assert_eq!(read(&r, path).await.0, StatusCode::NOT_FOUND);
        let (_, view) = call(&r, "GET", &settings, Some("alice"), Value::Null).await;
        assert_eq!(view["domains"][0]["id"], key);
        assert_eq!(view["domains"][0]["status"], "dns");
        assert_eq!(
            call(&r, "GET", &settings, Some("bob"), Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(
                &r,
                "POST",
                &settings,
                Some("alice"),
                json!({"hostname":"crew.allternitusercontent.com"})
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        run(&db,"UPDATE hosted_site_domains SET claimed=true,provider_id='certificate',phase='active',valid_until=now()-interval '1 second'").await;
        assert_eq!(read(&r, path).await.0, StatusCode::NOT_FOUND);
        run(
            &db,
            "UPDATE hosted_site_domains SET valid_until=now()+interval '1 minute'",
        )
        .await;
        assert_eq!(read(&r, path).await.1, read(&r, SITE).await.1);
        assert_eq!(read(&r, path).await.1["html"], "<p>one</p>");
        run(&db, "UPDATE hosted_sites SET enabled=false").await;
        assert_eq!(read(&r, path).await.0, StatusCode::NOT_FOUND);
        run(&db, "UPDATE hosted_sites SET enabled=true").await;
        let remove = format!("{settings}/{key}");
        assert_eq!(
            call(&r, "DELETE", &remove, Some("bob"), Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(&r, "DELETE", &remove, Some("alice"), Value::Null)
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(read(&r, path).await.0, StatusCode::NOT_FOUND);
        assert_eq!(read(&r, SITE).await.0, StatusCode::OK);
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT provider_id FROM hosted_domain_cleanup")
                .fetch_one(&db)
                .await
                .unwrap(),
            "certificate"
        );
    }

    #[tokio::test]
    async fn domain_check_is_owner_only_rate_limited_and_advisory() {
        let (r, db) = setup().await;
        assert_eq!(put(&r, change(0)).await.0, StatusCode::OK);
        run(&db, "INSERT INTO hosted_site_domains(id,artifact_id,hostname,proof,claimed,provider_id,phase,valid_until)
             VALUES ('00000000-0000-4000-8000-000000000001','web','store.brand.org',
             '00000000-0000-4000-8000-000000000002',true,'certificate','active',now()+interval '5 minutes')").await;
        let row = "SELECT jsonb_build_array(phase,claimed,valid_until,checked_at) FROM hosted_site_domains";
        let before: Value = sqlx::query_scalar(row).fetch_one(&db).await.unwrap();
        let domains = format!("{OWNER}/domains");
        let path = format!("{domains}/00000000-0000-4000-8000-000000000001/check");
        assert_eq!(
            call(&r, "POST", &path, Some("bob"), Value::Null).await.0,
            StatusCode::NOT_FOUND
        );
        let unknown = format!("{domains}/00000000-0000-4000-8000-000000000009/check");
        assert_eq!(
            call(&r, "POST", &unknown, Some("alice"), Value::Null)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        let (status, body) = call(&r, "POST", &path, Some("alice"), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        // No network in tests, so both lookups are unknown.
        assert_eq!(body["txt"], "unknown");
        assert_eq!(body["cname"], "unknown");
        assert_eq!(body["status"], "active");
        assert!(body["checked_at"].is_string());
        let (status, body) = call(&r, "POST", &path, Some("alice"), Value::Null).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(body.to_string().contains("check_too_soon"));
        let after: Value = sqlx::query_scalar(row).fetch_one(&db).await.unwrap();
        assert_eq!(before, after);
    }

    #[tokio::test]
    async fn token_callers_cannot_change_the_site_or_its_domains() {
        let (r, db) = setup().await;
        assert_eq!(put(&r, change(0)).await.0, StatusCode::OK);
        run(
            &db,
            "INSERT INTO hosted_site_domains(id,artifact_id,hostname,proof)
             VALUES ('00000000-0000-4000-8000-000000000001','web','store.brand.org',
             '00000000-0000-4000-8000-000000000002')",
        )
        .await;
        let domains = format!("{OWNER}/domains");
        for via in ["token", "device"] {
            for (method, path) in [
                ("PUT", OWNER.to_string()),
                ("POST", domains.clone()),
                (
                    "DELETE",
                    format!("{domains}/00000000-0000-4000-8000-000000000001"),
                ),
            ] {
                let req = Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .header("x-test-caller", json!({"id":"alice","via":via}).to_string())
                    .body(Body::from(json!({"hostname":"www.brand.org"}).to_string()))
                    .unwrap();
                let res = r.clone().oneshot(req).await.unwrap();
                assert_eq!(res.status(), StatusCode::FORBIDDEN);
                let body = res.into_body().collect().await.unwrap().to_bytes();
                assert!(String::from_utf8_lossy(&body).contains("session_required"));
            }
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM hosted_site_domains")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn concurrent_owner_changes_follow_pin_and_restore_without_publishing_drafts() {
        let (r, db) = setup().await;
        assert_eq!(read(&r, SITE).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            call(&r, "GET", OWNER, Some("alice"), Value::Null).await.1,
            json!({"host":"site-abcdefghijklmnop","revision":0,"enabled":false,"eligible":true,
                "version":1,"form_handle":null,"capabilities":[]})
        );
        assert_eq!(
            call(&r, "PUT", OWNER, Some("bob"), change(0)).await.0,
            StatusCode::NOT_FOUND
        );
        let (a, b) = tokio::join!(put(&r, change(0)), put(&r, change(0)));
        assert!(
            matches!(
                (a.0, b.0),
                (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
            ),
            "{a:?} {b:?}"
        );
        assert_eq!(
            read(&r, SITE).await.1,
            json!({"html":"<p>one</p>","version":1,"form_handle":null,"capabilities":[]})
        );
        run(&db,"UPDATE artifacts SET app_auto_publish=true WHERE id='web';
            INSERT INTO artifact_versions(artifact_id,version,body,body_format,size_bytes,sha256,author_id,author_kind)
            VALUES('web',2,'two','text/html',3,'b','alice','owner'),('web',3,'draft','text/html',5,'c','bob','member');
            UPDATE artifacts SET current_version=2 WHERE id='web';
            UPDATE artifacts SET current_version=3 WHERE id='web'").await;
        assert_eq!(read(&r, SITE).await.1["html"], "two");
        assert_eq!(
            read(&r, &format!("{SITE}?metadata=1")).await.1,
            json!({"version":2,"form_handle":null,"capabilities":[]})
        );
        assert_eq!(put(&r, change(1)).await.0, StatusCode::CONFLICT);
        let rollback = json!({"version":1,"expected_version":2,"auto_publish":false});
        assert_eq!(
            call(
                &r,
                "PATCH",
                "/api/v2/artifacts/web/app",
                Some("alice"),
                rollback
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(read(&r, SITE).await.1["html"], "<p>one</p>");
    }

    #[tokio::test]
    async fn a_waiting_draft_with_a_new_connector_leaves_the_public_site_up() {
        let (r, db) = setup().await;
        assert_eq!(put(&r, change(0)).await.0, StatusCode::OK);
        let before = read(&r, SITE).await;
        run(&db, r#"INSERT INTO artifact_versions(artifact_id,version,body,body_format,size_bytes,sha256,author_id,author_kind)
            VALUES('web',2,'draft','text/html',5,'b','assistant','bot');
            UPDATE artifacts SET current_version=2,capabilities='{"ai":true,"connectors":[{"connector":"gmail","tools":["send"]}]}' WHERE id='web'"#).await;
        assert_eq!(before.0, StatusCode::OK);
        assert_eq!(read(&r, SITE).await, before);
        for path in ["", "/content"] {
            let (status, app) = read(&r, &format!("/api/v2/public/apps/abcdefghijklmnop{path}")).await;
            assert_eq!(status, StatusCode::OK, "{app}");
            assert!(!app.to_string().contains("gmail"), "{app}");
        }
    }

    #[tokio::test]
    async fn publication_rechecks_scope_format_snapshot_org_kill_and_disable() {
        let (r, db) = setup().await;
        assert_eq!(put(&r, change(0)).await.0, StatusCode::OK);
        for (deny,allow) in [
            ("UPDATE artifacts SET app_install_scope='org'","UPDATE artifacts SET app_install_scope='link'"),
            ("UPDATE artifacts SET app_permission_tier='app'","UPDATE artifacts SET app_permission_tier='browser'"),
            ("UPDATE artifacts SET visibility='private'","UPDATE artifacts SET visibility='link' WHERE id='web'"),
            ("UPDATE artifact_versions SET body_format='text/markdown'","UPDATE artifact_versions SET body_format='text/html'"),
            ("UPDATE artifacts SET app_capability_snapshot=NULL","UPDATE artifacts SET app_capability_snapshot='{}'"),
            ("INSERT INTO org_artifact_settings(org_id) VALUES('team'); UPDATE artifacts SET org_id='team'",
             "UPDATE org_artifact_settings SET external_sharing=true"),
            ("UPDATE org_artifact_settings SET enabled=false","UPDATE org_artifact_settings SET enabled=true"),
        ]{
            run(&db,deny).await;
            assert_eq!(read(&r,SITE).await.0,StatusCode::NOT_FOUND,"{deny}");
            assert_eq!(read(&r,&format!("{SITE}?metadata=1")).await.0,StatusCode::NOT_FOUND);
            run(&db,allow).await;
            assert_eq!(read(&r,SITE).await.0,StatusCode::OK,"{allow}");
        }
        run(
            &db,
            "INSERT INTO share_links(id,user_id,kind,subject,artifact_id,subdomain,status)
            VALUES('k','alice','hosted','artifact','web','blocked','killed')",
        )
        .await;
        assert_eq!(read(&r, SITE).await.0, StatusCode::NOT_FOUND);
        let mut off = change(1);
        off["enabled"] = json!(false);
        off["expected_version"] = json!(99);
        assert_eq!(put(&r, off).await.1["enabled"], false);
        run(&db, "DELETE FROM share_links").await;
        assert_eq!(read(&r, SITE).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn simultaneous_publications_cannot_share_a_managed_alias() {
        let (r, db) = setup().await;
        run(&db, "INSERT INTO artifacts(id,owner_id,kind,title,visibility,app_slug,app_pinned_version,
                     app_permission_tier,app_install_scope,app_capability_snapshot)
                   VALUES('second','alice','page','Other','link','1234567890abcdef',1,'browser','link','{}');
                   INSERT INTO artifact_versions(artifact_id,version,body,body_format,size_bytes,sha256,author_id)
                   VALUES('second',1,'second','text/html',6,'c','alice')").await;
        let mut v = change(0);
        v["form_handle"] = json!("sample-service");
        v["capabilities"] = json!(["requests", "media", "schedule"]);
        let (one, two) = tokio::join!(
            put(&r, v.clone()),
            call(&r, "PUT", "/api/v2/artifacts/second/site", Some("alice"), v)
        );
        assert_ne!(one.0.is_success(), two.0.is_success(), "{one:?} {two:?}");
        let loser = if one.0.is_success() { two.0 } else { one.0 };
        assert!(matches!(
            loser,
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY
        ));
        assert_eq!(
            read(&r, MANAGED).await.1["html"],
            if one.0.is_success() {
                "<p>one</p>"
            } else {
                "second"
            }
        );
    }

    #[tokio::test]
    async fn managed_alias_requires_both_ownership_checks_and_live_service_grants() {
        let (r, db) = setup().await;
        let mut input = change(0);
        input["form_handle"] = json!("sample-service");
        input["capabilities"] = json!(["requests", "media", "schedule"]);
        run(&db, "UPDATE artifacts SET owner_id='bob' WHERE id='web'").await;
        assert_eq!(
            call(&r, "PUT", OWNER, Some("bob"), input.clone()).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        run(
            &db,
            "UPDATE artifacts SET owner_id='alice' WHERE id='web';
            UPDATE dl_members SET role='dispatcher' WHERE user_id='alice'",
        )
        .await;
        assert_eq!(
            put(&r, input.clone()).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        run(
            &db,
            "UPDATE dl_members SET role='owner' WHERE user_id='alice'",
        )
        .await;
        for invalid in [
            json!(["requests"]),
            json!(["requests", "schedule", "media", "admin"]),
            json!(["requests", "schedule", "media", "media"]),
        ] {
            let mut bad = input.clone();
            bad["capabilities"] = invalid;
            assert_eq!(put(&r, bad).await.0, StatusCode::UNPROCESSABLE_ENTITY);
        }
        assert_eq!(put(&r, input.clone()).await.1["host"], "sample-service");
        assert_eq!(read(&r, SITE).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            read(&r, MANAGED).await.1,
            json!({"html":"<p>one</p>","form_handle":"sample-service",
            "version":1,"capabilities":["requests","media","schedule"]})
        );
        assert_eq!(
            call(
                &r,
                "GET",
                "/api/v2/artifacts/source/site",
                Some("alice"),
                Value::Null
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        let asset = format!("{SERVICE}/catalog");
        assert_eq!(read(&r, &asset).await.0, StatusCode::OK);
        assert_eq!(
            call(&r, "POST", SERVICE, None, json!({"op":"gallery"}))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        input["revision"] = json!(1);
        input["capabilities"] = json!(["requests", "schedule", "media", "showcase"]);
        assert_eq!(put(&r, input.clone()).await.0, StatusCode::OK);
        assert!(
            authorize_service(&db, "sample-service", "source", Some("gallery"))
                .await
                .is_ok()
        );
        for (deny, restore) in [
            (
                "UPDATE hosted_forms SET enabled=false",
                "UPDATE hosted_forms SET enabled=true",
            ),
            (
                "UPDATE svc_config SET enabled=false",
                "UPDATE svc_config SET enabled=true",
            ),
            (
                "UPDATE dl_members SET role='driver' WHERE user_id='alice'",
                "UPDATE dl_members SET role='owner' WHERE user_id='alice'",
            ),
            (
                "UPDATE dl_workspaces SET deleted_at=now()",
                "UPDATE dl_workspaces SET deleted_at=NULL",
            ),
            (
                "INSERT INTO share_links(id,user_id,kind,subject,artifact_id,subdomain,status)
                VALUES('k','alice','hosted','artifact','source','legacy','killed')",
                "DELETE FROM share_links",
            ),
        ] {
            run(&db, deny).await;
            assert_eq!(read(&r, MANAGED).await.0, StatusCode::NOT_FOUND, "{deny}");
            assert_eq!(read(&r, &asset).await.0, StatusCode::NOT_FOUND);
            run(&db, restore).await;
            assert_eq!(read(&r, MANAGED).await.0, StatusCode::OK);
        }
        input["revision"] = json!(2);
        input["enabled"] = json!(false);
        assert_eq!(put(&r, input).await.0, StatusCode::OK);
        assert_eq!(read(&r, MANAGED).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            call(&r, "POST", SERVICE, None, json!({"op":"begin"}))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        run(&db, "DELETE FROM artifacts WHERE id='web'").await;
        assert_eq!(read(&r, &asset).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn generic_form_is_write_only_and_never_grants_service() {
        let (r, db) = setup().await;
        run(&db,"DELETE FROM hosted_forms;
            INSERT INTO hosted_forms(artifact_id,handle,enabled,spec) VALUES('source','qrstuvwxyz012345',true,'{}')").await;
        let mut v = change(0);
        v["form_handle"] = json!("qrstuvwxyz012345");
        v["capabilities"] = json!(["forms"]);
        assert_eq!(put(&r, v.clone()).await.0, StatusCode::UNPROCESSABLE_ENTITY);
        run(
            &db,
            "UPDATE artifacts SET owner_id='alice' WHERE id='source'",
        )
        .await;
        assert_eq!(put(&r, v.clone()).await.0, StatusCode::OK);
        assert_eq!(read(&r, SITE).await.1["html"], "<p>one</p>");
        v["revision"] = json!(1);
        v["capabilities"] = json!(["requests", "schedule", "media"]);
        assert_eq!(put(&r, v).await.0, StatusCode::UNPROCESSABLE_ENTITY);
        run(
            &db,
            "UPDATE artifacts SET app_pinned_version=NULL WHERE id='source'",
        )
        .await;
        assert_eq!(read(&r, SITE).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn catalog_and_reserved_addresses() {
        let (r, db) = setup().await;
        let list = read(&r, "/api/v2/public/site-capabilities").await.1;
        let cards = list["capabilities"].as_array().unwrap();
        assert_eq!(cards.len(), 8);
        let mut ops = std::collections::HashSet::new();
        for card in cards {
            assert!(card["example"]
                .as_str()
                .unwrap()
                .contains("window.Allternit"));
            for op in card["operations"].as_array().unwrap() {
                assert!(ops.insert(op.as_str().unwrap()));
            }
        }
        assert_eq!(ops.len(), 21);
        assert!(share_links::check_subdomain("Site-abcdefghijklmnop").is_err());
        assert!(share_links::reserved_name("crew-abc"));
        assert!(sqlx::query(
            "INSERT INTO share_links(id,user_id,kind,subject,subdomain)
            VALUES('taken','bob','live','port','sample-service')"
        )
        .execute(&db)
        .await
        .is_err());
        for name in [
            "abcdefghijklmnop",
            "site-abc",
            "site-abcdefghijklmnop.example",
            "sample-service",
        ] {
            assert_eq!(
                read(&r, &format!("/api/v2/public/sites/{name}")).await.0,
                StatusCode::NOT_FOUND
            );
        }
    }
}
