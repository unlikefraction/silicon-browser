-- Language websites are asked for. NULL marks sessions from before it was recorded.
ALTER TABLE sessions ADD COLUMN language TEXT;
