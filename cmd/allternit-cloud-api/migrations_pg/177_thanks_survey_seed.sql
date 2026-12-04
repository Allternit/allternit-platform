-- 177_thanks_survey_seed.sql
--
-- Seeds the thank-you survey `thanks-2026-12` (contract §10) as a draft.
-- Eoj reviews the questions on the admin Surveys page and opens it before
-- the thank-you broadcast goes out. Question shape:
-- { id, text, type (multi | scale_1_5 | text | yes_no), options?, optional? }.
--
-- Additive, idempotent: an existing row (already edited in admin) is kept.

INSERT INTO public.surveys (id, title, questions, status)
VALUES (
    'thanks-2026-12',
    'How is Allternit going?',
    '[
      {"id": "signed_up_to", "text": "What did you sign up to do?", "type": "multi",
       "options": ["chat with AI models", "bots that do work for me", "coding with Gizzi",
                   "a cloud computer", "voice or phone", "something else"]},
      {"id": "how_its_going", "text": "How has it gone so far?", "type": "scale_1_5"},
      {"id": "in_the_way", "text": "What got in your way?", "type": "text", "optional": true},
      {"id": "build_next", "text": "What should we build next?", "type": "text", "optional": true},
      {"id": "may_email", "text": "May we email you about your answers?", "type": "yes_no"}
    ]'::jsonb,
    'draft'
)
ON CONFLICT (id) DO NOTHING;
